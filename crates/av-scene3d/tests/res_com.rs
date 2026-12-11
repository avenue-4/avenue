//! The COM faces of the 3D resources: the model resource (creation gates, faces, serial read
//! from a database record, the getters that reach the framework's texture-binding service), the
//! model instance and mesh-and-material objects it hands out with their mesh slots, the FSH
//! texture resource and the sprite-animation resources. Records are built in memory; the
//! texture-binding service is a fake registered in a test World.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;

use av_iface::{
    MeshAndMaterialInterface, ModelInstanceAnimatedInterface, ModelInstanceInterface, Object, ResModelInterface,
    ResSpriteAnimInterface, ResSpriteAnimTableInterface, ResTexture,
};
use av_scene3d::fsh_texture::IID_IS3D_RES_TEXTURE;
use av_scene3d::material::Material;
use av_scene3d::model::{
    IID_IS3D_MESH_AND_MATERIAL, IID_IS3D_MODEL_INSTANCE, IID_IS3D_MODEL_INSTANCE_ANIMATED, ModelInstance,
};
use av_scene3d::res_com::{
    FSHTextureRes, IID_S3D_RES_MODEL_PORT, MeshAndMaterialCom, MeshSlots, ModelInstanceCom, ResModelPort, ResModelRes,
    ResSpriteAnimPort, ResSpriteAnimRes, ResSpriteAnimTablePort, ResSpriteAnimTableRes, anim_info_of,
    create_sprite_anim_resource, res_model_of_anim_info, sprite_anim_serial_read,
};
use av_scene3d::res_model::{
    IID_IGZPERSIST_RESOURCE, IID_IS3D_RES_MODEL, IndexArray, ModelData, ModelMesh, ResModel, TYPE_S3D,
};
use av_scene3d::sprite_anim::{IID_IS3D_RES_SPRITE_ANIM_TABLE, TYPE_SPRITE_ANIM, TYPE_SPRITE_ANIM_TABLE};
use av_scene3d::texture_binding::{DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID, TYPE_FSH, TextureBindingRef};
use av_testkit::World;
use av_testkit::api::{FakeTextureBindingFactoryInterface, TextureBindingFactoryInterface as BindingService};
use av_testkit::dat::BytesRecord;
use framework::object::RoleLookup;
use persist::dbpf::TGI;
use persist::iface::PersistResourceInterface;

use crate::geometry::model_record;
use crate::model_instance::{G0, G1, MODEL_GROUP, Textures, model, plain_model, vertex_array};
use crate::sprite_anim::{INST, anim_record, table_record};

/// The model the records are read under.
const KEY: TGI = TGI { type_id: TYPE_S3D, group_id: MODEL_GROUP, instance_id: 0x0042_0042 };
/// `SysServPtr<TextureBindingFactoryInterface>`: the service the model getters ask for.
const SID_TEXTURE_BINDING_FACTORY: u32 = 0x1ac0_e11a;
/// The alternative FSH type the FSH reader also accepts.
const TYPE_FSH_ALT: u32 = 0x7ab5_0e45;

/// The framework's texture-binding service: records each `GetBinding` key and answers the
/// `(group, instance)` pairs in `found` with a binding whose driver texture is the instance.
struct BindingSvc {
    found: Vec<(u32, u32)>,
    asked: RefCell<Vec<(u32, u32, u32)>>,
}

impl Object for BindingSvc {
    framework::interfaces! { BindingSvc { dyn BindingService, dyn Object } }
}

impl FakeTextureBindingFactoryInterface for BindingSvc {
    fn get_binding_by_key(&self, key: &TGI) -> Option<Rc<TextureBindingRef>> {
        self.asked.borrow_mut().push((key.type_id, key.group_id, key.instance_id));
        self.found
            .contains(&(key.group_id, key.instance_id))
            .then(|| Rc::new(TextureBindingRef::standalone(vec![key.instance_id])))
    }
}

/// A World whose texture-binding service finds the given `(group, instance)` pairs.
fn world(found: &[(u32, u32)]) -> (World, Rc<BindingSvc>) {
    let svc = Rc::new(BindingSvc { found: found.to_vec(), asked: RefCell::default() });
    let w = World::builder().service::<dyn BindingService>(SID_TEXTURE_BINDING_FACTORY, svc.clone()).build();
    (w, svc)
}

/// A model resource as the factory makes it, keyed `key`.
fn model_res(key: TGI) -> Rc<ResModelRes> {
    let r = ResModelRes::create(TYPE_S3D, IID_IS3D_RES_MODEL).expect("the S3D type and model interface");
    assert!(PersistResourceInterface::set_key(&*r, &key));
    r
}

/// A model resource holding `m`.
fn holding(m: ResModel) -> Rc<ResModelRes> {
    let r = model_res(KEY);
    r.set_model(m);
    r
}

/// A material whose first layer names texture `0x1234`.
fn textured() -> Material {
    let mut m = Material { layer_count: 1, ..Material::default() };
    m.layers[0].texture_id = 0x1234;
    m
}

fn bounds_of(b: &av_iface::BoundingBox) -> ([f32; 3], [f32; 3]) {
    ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z])
}

/// The box of a vertex group.
fn group_box(g: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let b = vertex_array(g).bbox;
    (b.min, b.max)
}

// ---------------------------------------------------------------------------------------------
// The model resource
// ---------------------------------------------------------------------------------------------

/// The factory makes a model resource for the 3D type only, and only when asked for the
/// persist-resource base or the model interface.
/// Why: the resource manager creates every 3D record through this gate; any other request must
/// fail without a half-built object.
#[test]
fn the_model_resource_is_made_for_the_s3d_type_and_its_two_interfaces_only() {
    assert!(ResModelRes::create(TYPE_S3D, IID_IGZPERSIST_RESOURCE).is_some());
    assert!(ResModelRes::create(TYPE_S3D, IID_IS3D_RES_MODEL).is_some());
    for iid in [0, 1, IID_IS3D_MODEL_INSTANCE, IID_IS3D_MESH_AND_MATERIAL, IID_S3D_RES_MODEL_PORT] {
        assert!(ResModelRes::create(TYPE_S3D, iid).is_none(), "iid {iid:#x}");
    }
    for type_id in [0, TYPE_FSH, TYPE_SPRITE_ANIM, TYPE_S3D + 1] {
        assert!(ResModelRes::create(type_id, IID_IS3D_RES_MODEL).is_none(), "type {type_id:#x}");
    }
}

/// A new model resource has the zero key and an empty model whose animation mode is 3.
/// Why: the object exists before its record is read; the key comes from the resource manager.
#[test]
fn a_new_model_resource_is_empty_with_a_zero_key() {
    let r = ResModelRes::create(TYPE_S3D, IID_IGZPERSIST_RESOURCE).unwrap();
    assert_eq!(PersistResourceInterface::get_key(&*r), TGI { type_id: 0, group_id: 0, instance_id: 0 });
    assert_eq!(PersistResourceInterface::get_type(&*r), 0);
    let m = r.model();
    assert!(m.vertex_arrays.is_empty() && m.meshes.is_empty() && m.materials.borrow().is_empty());
    // SAFETY: the pointer comes from the live resource's own model.
    let a = unsafe { anim_info_of(r.get_anim_info()) };
    assert_eq!((a.num_frames, a.num_meshes, a.anim_mode), (0, 0, 3));
}

/// The resource answers the persist-resource, model and port faces, and the concrete type is
/// found back from any of them; it answers no instance face and not the base unknown id.
/// Why: the resource manager hands out the persist face; the renderer reaches the model data
/// through the others.
#[test]
fn the_model_resource_answers_its_persist_model_and_port_faces_only() {
    let r = model_res(KEY);
    let model: Rc<dyn ResModelInterface> = r.role::<dyn ResModelInterface>().expect("the model face");
    let persist: Rc<dyn PersistResourceInterface> = r.role::<dyn PersistResourceInterface>().expect("the persist face");
    assert!(r.role::<dyn ResModelPort>().is_some());
    assert!(r.find_id(IID_IS3D_RES_MODEL).is_some() && r.find_id(IID_IGZPERSIST_RESOURCE).is_some());
    assert!(r.find_id(1).is_none(), "not the base unknown id");
    assert!(r.find_id(IID_IS3D_MODEL_INSTANCE).is_none() && r.find_id(IID_IS3D_MESH_AND_MATERIAL).is_none());
    assert!(r.role::<dyn ModelInstanceInterface>().is_none());
    for back in [ResModelRes::concrete(&model), ResModelRes::concrete(&persist)] {
        assert!(Rc::ptr_eq(&back.expect("the concrete model"), &r));
    }
    assert_eq!(persist.get_key(), KEY);
}

/// A serial read under the 3D key fills the model from the record's bytes and keeps the key.
/// Why: this is how every building and prop model reaches the game.
#[test]
fn a_serial_read_under_the_s3d_key_fills_the_model() {
    let r = model_res(KEY);
    let bytes = model_record(1, 0, &[G0, G1], &[0, 1]);
    assert!(r.serial_read(&*BytesRecord::new(KEY, bytes)));
    let m = r.model();
    assert_eq!(m.key, KEY);
    assert_eq!(m.vertex_arrays.len(), 2);
    assert_eq!(m.meshes.len(), 1);
    assert_eq!(m.meshes[0].frames.iter().map(|f| f.vertex).collect::<Vec<_>>(), [0, 1]);
    // SAFETY: the pointer comes from the live resource's own model.
    let a = unsafe { anim_info_of(r.get_anim_info()) };
    assert_eq!((a.num_frames, a.frame_rate, a.anim_mode, a.num_meshes), (2, 15, 1, 1));
}

/// Without a key (type 0) the read fails and the empty model stays.
/// Why: the reader checks the resource's own type, set by the resource manager before the read.
#[test]
fn a_serial_read_without_the_s3d_key_fails() {
    let bytes = model_record(1, 0, &[G0], &[0]);
    let r = ResModelRes::create(TYPE_S3D, IID_IS3D_RES_MODEL).unwrap();
    let before = r.model();
    assert!(!r.serial_read(&*BytesRecord::new(KEY, bytes.clone())));
    assert!(Rc::ptr_eq(&before, &r.model()));
    let fsh_keyed = model_res(TGI { type_id: TYPE_FSH, ..KEY });
    assert!(!fsh_keyed.serial_read(&*BytesRecord::new(KEY, bytes)));
    assert!(fsh_keyed.model().meshes.is_empty());
}

/// Every proper prefix of a valid record, a foreign magic and an unknown version fail, and the
/// model read before stays in place.
/// Why: a truncated or corrupt record in a plugin must not replace or break a loaded model.
#[test]
fn corrupt_and_truncated_records_fail_and_keep_the_previous_model() {
    let r = model_res(KEY);
    let good = model_record(1, 0, &[G0, G1], &[0, 1]);
    assert!(r.serial_read(&*BytesRecord::new(KEY, good.clone())));
    let loaded = r.model();
    for n in 0..good.len() {
        assert!(!r.serial_read(&*BytesRecord::new(KEY, good[..n].to_vec())), "a {n}-byte prefix");
    }
    let mut magic = good.clone();
    magic[..4].copy_from_slice(b"3DMX");
    assert!(!r.serial_read(&*BytesRecord::new(KEY, magic)));
    assert!(!r.serial_read(&*BytesRecord::new(KEY, model_record(2, 0, &[G0], &[0]))));
    assert!(!r.serial_read(&*BytesRecord::new(KEY, model_record(1, 6, &[G0], &[0]))));
    assert!(Rc::ptr_eq(&loaded, &r.model()), "the loaded model is kept");
}

/// `set_model` replaces the model; the model bounds are the union of every frame's groups, and an
/// empty model has the empty box (min 1, max 0).
/// Why: the bounds decide culling and picking of the whole model.
#[test]
fn set_model_replaces_the_model_and_the_bounds_follow_it() {
    let r = model_res(KEY);
    let mut b = av_iface::BoundingBox::default();
    r.get_model_bounds(&mut b);
    assert_eq!(bounds_of(&b), ([1.0; 3], [0.0; 3]));
    r.set_model(model(&[G0, G1], &[0, 1], Material::default()));
    r.get_model_bounds(&mut b);
    assert_eq!(bounds_of(&b), ([-1.0, -2.0, 0.0], [10.0, 4.0, 5.0]));
    r.set_model(plain_model());
    r.get_model_bounds(&mut b);
    assert_eq!(bounds_of(&b), group_box(G0));
}

/// The animation-info pointer is the model's own `anim` field, and stepping back from it finds the
/// model.
/// Why: the animated readers reach the model's registration points through this pointer.
#[test]
fn the_anim_info_pointer_leads_back_to_its_model() {
    let r = holding(model(&[G0, G1], &[1, 0, 1], Material::default()));
    let p = r.get_anim_info();
    // SAFETY: `p` comes from the live resource's own model, which `r` keeps alive.
    let (a, m) = unsafe { (anim_info_of(p), res_model_of_anim_info(p)) };
    assert_eq!(a.num_frames, 3);
    assert!(std::ptr::eq(m, Rc::as_ptr(&r.model())));
    assert!(std::ptr::eq(a, &r.model().anim));
}

/// A model instance of an existing frame holds this resource and the model's bounds (the union over
/// every frame); a missing frame makes nothing and leaves the out slot as it was.
/// Why: the automata ask for frames by number; a bad number must fail cleanly.
#[test]
fn a_model_instance_is_handed_out_for_an_existing_frame_only() {
    let (_w, _svc) = world(&[]);
    let r = holding(model(&[G0, G1], &[0, 1], Material::default()));
    let mut out = None;
    assert!(r.get_model_instance(1, &mut out));
    let inst = out.expect("an instance of frame 1");
    let mut b = av_iface::BoundingBox::default();
    inst.get_bounds(&mut b);
    assert_eq!(bounds_of(&b), ([-1.0, -2.0, 0.0], [10.0, 4.0, 5.0]), "the model's bounds, not the frame's");
    let back = inst.get_res_model().expect("the instance keeps its resource");
    assert!(Rc::ptr_eq(&ResModelRes::concrete(&back).unwrap(), &r));
    assert_eq!(inst.as_mesh_and_material().expect("the mesh face").mesh_count(), 1);

    let mut kept: Option<Rc<dyn ModelInstanceInterface>> = Some(inst.clone());
    assert!(!r.get_model_instance(2, &mut kept));
    assert!(Rc::ptr_eq(kept.as_ref().unwrap(), &inst), "a failed call leaves the slot alone");
}

/// An animated instance is handed out for an existing frame only, like the plain one.
/// Why: animated props (flags, vehicles) use this getter.
#[test]
fn an_animated_instance_is_handed_out_for_an_existing_frame_only() {
    let (_w, _svc) = world(&[]);
    let r = holding(model(&[G0, G1], &[0, 1], Material::default()));
    let mut out: Option<Rc<dyn ModelInstanceAnimatedInterface>> = None;
    assert!(!r.get_model_instance_animated(2, &mut out));
    assert!(out.is_none());
    assert!(r.get_model_instance_animated(0, &mut out));
    assert!(out.is_some());
}

/// The mesh-and-material getter hands out mesh `i` of the model as its own object; a mesh the
/// model does not have fails.
/// Why: the lot editor previews a model's meshes one by one.
#[test]
fn mesh_and_material_is_handed_out_for_an_existing_mesh_only() {
    let (_w, _svc) = world(&[]);
    let r = holding(plain_model());
    let mut out = None;
    assert!(!r.get_mesh_and_material(1, &mut out));
    assert!(out.is_none());
    assert!(r.get_mesh_and_material(0, &mut out));
    let mm = out.unwrap();
    assert!(mm.find_id(IID_IS3D_MESH_AND_MATERIAL).is_some());
    assert!(mm.find_id(IID_IS3D_MODEL_INSTANCE).is_none());
}

/// The frame getter fills one mesh and one material per model mesh with the frame's groups;
/// frames past the count fail.
/// Why: the renderer pulls frames of animated models through this getter.
#[test]
fn the_frame_getter_fills_the_frame_and_refuses_missing_frames() {
    let (_w, _svc) = world(&[]);
    let r = holding(model(&[G0, G1], &[1, 0], Material::default()));
    let mut d = ModelData::default();
    assert!(r.get_model_frame(0, &mut d));
    assert_eq!((d.meshes.len(), d.materials.len()), (1, 1));
    assert!(Arc::ptr_eq(d.meshes[0].vertices.as_ref().unwrap(), &r.model().vertex_arrays[1]));
    assert!(r.get_model_frame(1, &mut d));
    assert!(Arc::ptr_eq(d.meshes[0].vertices.as_ref().unwrap(), &r.model().vertex_arrays[0]));
    assert!(!r.get_model_frame(2, &mut d));
}

/// The getters ask the framework's texture-binding service for a missing texture in the default
/// group, then in the model's group, then for the fallback texture; the texture id is cleared so
/// the next getter does not ask again.
/// Why: a model whose texture is missing still draws, with the fallback texture.
#[test]
fn the_getters_bind_textures_through_the_framework_service() {
    let (_w, svc) = world(&[]);
    let r = holding(model(&[G0], &[0, 0], textured()));
    let mut d = ModelData::default();
    assert!(r.get_model_frame(0, &mut d));
    assert_eq!(
        *svc.asked.borrow(),
        [
            (TYPE_FSH, DEFAULT_RES_GROUP, 0x1234),
            (TYPE_FSH, MODEL_GROUP, 0x1234),
            (TYPE_FSH, DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID)
        ]
    );
    assert_eq!(d.materials[0].layers[0].texture_id, 0);
    let mut out = None;
    assert!(r.get_model_instance(1, &mut out));
    assert_eq!(svc.asked.borrow().len(), 3, "the cleared texture is not asked again");
}

/// A texture the service finds in the model's group is bound in the handed-out frame.
/// Why: custom content ships its textures in the model's own group.
#[test]
fn a_texture_found_by_the_service_is_bound_in_the_frame() {
    let (_w, svc) = world(&[(MODEL_GROUP, 0x1234)]);
    let r = holding(model(&[G0], &[0], textured()));
    let mut d = ModelData::default();
    assert!(r.get_model_frame(0, &mut d));
    assert_eq!(svc.asked.borrow().len(), 2);
    assert_eq!(d.materials[0].layers[0].texture_id, 0x1234);
    assert_eq!(d.materials[0].layers[0].binding.as_ref().map(|b| b.texture(0)), Some(0x1234));
}

/// Without the framework's texture-binding service the getters cannot run.
/// Why: the original dereferences the missing service; the port stops with a clear message.
#[test]
#[should_panic(expected = "cIS3DTextureBindingFactory")]
fn the_getters_need_the_texture_binding_service() {
    let _w = World::builder().build();
    let r = holding(plain_model());
    let mut d = ModelData::default();
    r.get_model_frame(0, &mut d);
}

// ---------------------------------------------------------------------------------------------
// Mesh slots, the instance and mesh-and-material objects
// ---------------------------------------------------------------------------------------------

/// A frame of one mesh using `va`, the triangle index array and no primitives.
fn frame_with(va: &Arc<av_scene3d::res_model::VertexArray>, ia: &Arc<IndexArray>) -> ModelData {
    let mut d = ModelData::default();
    d.meshes.push(ModelMesh { vertices: Some(va.clone()), indices: Some(ia.clone()), prims: None });
    d.materials.push(Material::default());
    d
}

/// Each mesh slot points at the frame's arrays and owns one count of each (plus one held by the
/// copy of the frame's meshes the slots sync against), released when the slots drop; an empty
/// array is a null pointer.
/// Why: the renderer swaps vertex arrays through these pointers; a count it does not own would
/// free an array the model still holds.
#[test]
fn mesh_slots_own_one_count_of_each_array_until_dropped() {
    let va = vertex_array(G0);
    let ia = Arc::new(IndexArray { indices: vec![0, 1, 2] });
    let d = frame_with(&va, &ia);
    assert_eq!((Arc::strong_count(&va), Arc::strong_count(&ia)), (2, 2));
    let mut s = MeshSlots::new(&d);
    assert_eq!((s.len(), s.is_empty()), (1, false));
    assert_eq!((Arc::strong_count(&va), Arc::strong_count(&ia)), (4, 4), "the slot and the synced copy");
    // SAFETY: slot 0 exists and `s` is alive.
    let slot = unsafe { &*s.slot_ptr(0) };
    assert_eq!(slot.vertices, Arc::as_ptr(&va) as *mut c_void);
    assert_eq!(slot.indices, Arc::as_ptr(&ia) as *mut c_void);
    assert!(slot.primitives.is_null());
    drop(s);
    assert_eq!((Arc::strong_count(&va), Arc::strong_count(&ia)), (2, 2));
    assert!(MeshSlots::new(&ModelData::default()).is_empty());
}

/// Syncing with the same arrays keeps the slots; syncing after an array changed repoints the slot
/// and gives the old array's count back.
/// Why: frames of animated models swap arrays every tick; the counts must stay balanced.
#[test]
fn syncing_mesh_slots_repoints_changed_arrays_only() {
    let (va, vb) = (vertex_array(G0), vertex_array(G1));
    let ia = Arc::new(IndexArray { indices: vec![0, 1, 2] });
    let mut d = frame_with(&va, &ia);
    let mut s = MeshSlots::new(&d);
    s.sync(&d);
    assert_eq!(Arc::strong_count(&va), 4, "an unchanged frame keeps its slots");
    d.meshes[0].vertices = Some(vb.clone());
    s.sync(&d);
    // SAFETY: slot 0 exists and `s` is alive.
    assert_eq!(unsafe { (*s.slot_ptr(0)).vertices }, Arc::as_ptr(&vb) as *mut c_void);
    assert_eq!((Arc::strong_count(&va), Arc::strong_count(&vb)), (1, 4));
    assert_eq!(Arc::strong_count(&ia), 4, "the index slot is reassigned without leaking a count");
    d.meshes.clear();
    s.sync(&d);
    assert!(s.is_empty());
    assert_eq!((Arc::strong_count(&vb), Arc::strong_count(&ia)), (1, 1));
}

/// An instance of frame 0 of the plain model as a COM object.
fn instance_com(res: Option<Rc<dyn ResModelInterface>>) -> Rc<ModelInstanceCom> {
    let inst = ModelInstance::new(Rc::new(plain_model()), 0, &Textures::none()).expect("frame 0");
    ModelInstanceCom::new(inst, res)
}

/// The instance object answers the instance, mesh-and-material and unknown ids, not the animated
/// one, and its mesh face is the same object.
/// Why: the renderer reaches the meshes of any instance through these faces.
#[test]
fn the_instance_object_answers_instance_mesh_and_unknown_faces() {
    let i = instance_com(None);
    for iid in [IID_IS3D_MODEL_INSTANCE, IID_IS3D_MESH_AND_MATERIAL, 1] {
        assert!(i.find_id(iid).is_some(), "iid {iid:#x}");
    }
    assert!(i.find_id(IID_IS3D_MODEL_INSTANCE_ANIMATED).is_none());
    assert!(i.find_id(IID_IS3D_RES_MODEL).is_none());
    let mm = i.as_mesh_and_material().unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&mm), Rc::as_ptr(&i)));
    assert!(i.get_res_model().is_none());
    let r = model_res(KEY);
    let with_res = instance_com(Some(r.clone()));
    assert!(Rc::ptr_eq(&ResModelRes::concrete(&with_res.get_res_model().unwrap()).unwrap(), &r));
}

/// Owner, custom data, properties and draw attributes go through to the instance; the sort value
/// is the instance's.
/// Why: the occupants that own an instance keep their state in it.
#[test]
fn the_instance_object_forwards_its_state() {
    let i = instance_com(None);
    let owner: Rc<dyn Object> = model_res(KEY);
    i.set_owner(Some(&owner));
    assert!(Rc::ptr_eq(&i.get_owner().unwrap(), &owner));
    i.set_owner(None);
    assert!(i.get_owner().is_none());
    let data = std::ptr::without_provenance_mut::<c_void>(0x00c0_ffee);
    i.set_custom_data(data);
    assert_eq!(i.get_custom_data(), data);
    assert_eq!(i.inst.borrow().get_custom_data(), 0x00c0_ffee);
    i.set_properties(0x15);
    assert_eq!((i.get_properties(), i.inst.borrow().get_properties()), (0x15, 0x15));
    assert_eq!(i.get_draw_attributes(), i.inst.borrow().get_draw_attributes());
    let mut sort = 0xFFFF_FFFF;
    i.get_sort_value(&mut sort);
    assert_eq!(sort, i.inst.borrow().sort_value());
}

/// The mesh pointer of the instance object points at the frame's arrays, and the material pointer
/// writes through to the frame.
/// Why: the renderer and the model processor edit the frame in place through these pointers.
#[test]
fn the_instance_object_hands_out_interior_mesh_and_material_pointers() {
    let i = instance_com(None);
    assert_eq!(i.mesh_count(), 1);
    let va = i.inst.borrow().data.meshes[0].vertices.clone().unwrap();
    // SAFETY: mesh 0 exists and `i` is alive.
    assert_eq!(unsafe { (*i.mesh(0)).vertices }, Arc::as_ptr(&va) as *mut c_void);
    assert_eq!(i.mesh(0), i.mesh_mut(0).cast_const());
    // SAFETY: material 0 exists and `i` is alive; no borrow of the frame is held.
    unsafe { (*i.material_mut(0)).flags = 0x77 };
    assert_eq!(i.inst.borrow().data.materials[0].flags, 0x77);
    // SAFETY: as above.
    assert_eq!(unsafe { (*i.material(0)).flags }, 0x77);
}

/// A material index past the frame panics instead of reading outside it.
/// Why: the original reads past the vector; the port refuses.
#[test]
#[should_panic(expected = "out of bounds")]
fn a_material_past_the_frame_panics() {
    let i = instance_com(None);
    let _ = i.material(1);
}

/// The mesh-and-material object answers its own face and the unknown id only, counts its mesh
/// slots, and writes materials through to its frame.
/// Why: the lot editor's mesh previews are these objects.
#[test]
fn the_mesh_and_material_object_counts_its_meshes_and_writes_through() {
    let va = vertex_array(G0);
    let ia = Arc::new(IndexArray { indices: vec![0, 1, 2] });
    let mut d = frame_with(&va, &ia);
    d.meshes.push(ModelMesh::default());
    d.materials.push(Material::default());
    let mm = MeshAndMaterialCom::new(d);
    assert!(mm.find_id(IID_IS3D_MESH_AND_MATERIAL).is_some() && mm.find_id(1).is_some());
    assert!(mm.find_id(IID_IS3D_MODEL_INSTANCE).is_none());
    assert_eq!(mm.mesh_count(), 2);
    // SAFETY: meshes 0 and 1 exist and `mm` is alive.
    let (m0, m1) = unsafe { (&*mm.mesh(0), &*mm.mesh(1)) };
    assert_eq!(m0.vertices, Arc::as_ptr(&va) as *mut c_void);
    assert!(m1.vertices.is_null() && m1.indices.is_null() && m1.primitives.is_null());
    // SAFETY: material 1 exists; no borrow of the frame is held.
    unsafe { (*mm.material_mut(1)).layer_count = 2 };
    assert_eq!(mm.data.borrow().materials[1].layer_count, 2);
    assert_eq!(Arc::strong_count(&va), 4, "the frame, the slot and the synced copy");
    drop(mm);
    assert_eq!(Arc::strong_count(&va), 1);
}

// ---------------------------------------------------------------------------------------------
// The FSH texture resource
// ---------------------------------------------------------------------------------------------

/// An FSH file of one `code` entry of `width` by `height` with `mips` mip levels, followed by
/// `payload` bytes counting up from 0.
fn fsh(code: u8, width: u16, height: u16, mips: u32, payload: usize) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"SHPI");
    b.extend_from_slice(&0u32.to_le_bytes()); // file size, set below
    b.extend_from_slice(&1u32.to_le_bytes()); // entries
    b.extend_from_slice(b"G264");
    b.extend_from_slice(b"0000");
    b.extend_from_slice(&24u32.to_le_bytes()); // the entry's offset
    b.extend_from_slice(&u32::from(code).to_le_bytes()); // code, no attachment
    b.extend_from_slice(&width.to_le_bytes());
    b.extend_from_slice(&height.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // centre
    b.extend_from_slice(&(mips << 28).to_le_bytes());
    b.extend((0..payload).map(|i| u8::try_from(i % 256).unwrap()));
    let size = u32::try_from(b.len()).unwrap();
    b[4..8].copy_from_slice(&size.to_le_bytes());
    b
}

const FSH_KEY: TGI = TGI { type_id: TYPE_FSH, group_id: DEFAULT_RES_GROUP, instance_id: 0x0bad_f00d };

/// A texture resource as the factory makes it, keyed `key`.
fn texture_res(key: TGI) -> Rc<FSHTextureRes> {
    let t = FSHTextureRes::create(TYPE_FSH, IID_IS3D_RES_TEXTURE).expect("the FSH type");
    assert!(PersistResourceInterface::set_key(&*t, &key));
    t
}

/// `(frames, levels, width, height, format, data type)` and each level's `(length, first byte)`.
type Info = ((u32, u32, u32, u32, u32, u32), Vec<(usize, u8)>);

fn info(t: &FSHTextureRes) -> Info {
    // SAFETY: the pointer is the live resource's own buffer info; nothing reads it after a later read.
    let i = unsafe { &*t.get_buf_info() };
    (
        (i.frames, i.levels, i.width, i.height, i.format, i.data_type),
        i.level_data.iter().map(|l| (l.len(), l.first().copied().unwrap_or(0xEE))).collect(),
    )
}

/// The factory makes an FSH texture for the FSH type only, and only for the texture or
/// persist-resource interface; the texture answers those two faces.
/// Why: the resource manager creates every texture record through this gate.
#[test]
fn the_texture_resource_is_made_for_the_fsh_type_and_its_two_interfaces_only() {
    assert!(FSHTextureRes::create(TYPE_FSH, IID_IGZPERSIST_RESOURCE).is_some());
    let t = FSHTextureRes::create(TYPE_FSH, IID_IS3D_RES_TEXTURE).unwrap();
    assert!(t.find_id(IID_IS3D_RES_TEXTURE).is_some() && t.find_id(IID_IGZPERSIST_RESOURCE).is_some());
    assert!(t.find_id(1).is_none() && t.find_id(IID_IS3D_RES_MODEL).is_none());
    for iid in [0, 1, IID_IS3D_RES_MODEL] {
        assert!(FSHTextureRes::create(TYPE_FSH, iid).is_none(), "iid {iid:#x}");
    }
    for type_id in [0, TYPE_S3D, TYPE_FSH_ALT] {
        assert!(FSHTextureRes::create(type_id, IID_IS3D_RES_TEXTURE).is_none(), "type {type_id:#x}");
    }
    assert_eq!(info(&t), ((0, 0, 0, 0, 0, 0), Vec::new()), "a new texture has no buffer info");
}

/// A 2x2 ARGB8888 record (code 0x7D) reads into one frame of one level: format 3, data type 1, the
/// level pointing at the pixels after the 16-byte entry header.
/// Why: the texture-binding pool uploads the levels straight from this info.
#[test]
fn an_argb8888_record_reads_into_the_buffer_info() {
    let t = texture_res(FSH_KEY);
    assert!(t.serial_read(&*BytesRecord::new(FSH_KEY, fsh(0x7D, 2, 2, 0, 16))));
    assert_eq!(info(&t), ((1, 1, 2, 2, 3, 1), vec![(16, 0)]));
}

/// The mip levels follow each other at 16-byte aligned offsets after the first: a 4x4 ARGB8888
/// texture of two mips has levels of 64, 16 and 4 bytes at payload offsets 0, 64 and 80.
/// Why: the uploader reads each mip from its own offset.
#[test]
fn mip_levels_start_at_aligned_offsets() {
    let t = texture_res(FSH_KEY);
    assert!(t.serial_read(&*BytesRecord::new(FSH_KEY, fsh(0x7D, 4, 4, 2, 84))));
    assert_eq!(info(&t), ((1, 3, 4, 4, 3, 1), vec![(84, 0), (20, 64), (4, 80)]));
}

/// Bytes after the declared file size are ignored; the alternative FSH type also reads.
/// Why: records may be padded; the reader honours both FSH type ids.
#[test]
fn trailing_bytes_are_ignored_and_the_alternative_type_reads() {
    let t = texture_res(FSH_KEY);
    let mut padded = fsh(0x7D, 2, 2, 0, 16);
    padded.extend_from_slice(&[0xAB; 8]);
    assert!(t.serial_read(&*BytesRecord::new(FSH_KEY, padded)));
    assert_eq!(info(&t), ((1, 1, 2, 2, 3, 1), vec![(16, 0)]));
    let alt = TGI { type_id: TYPE_FSH_ALT, ..FSH_KEY };
    let t = texture_res(alt);
    assert!(t.serial_read(&*BytesRecord::new(alt, fsh(0x7D, 2, 2, 0, 16))));
}

/// Reads fail without the FSH key, and on a foreign magic, a file cut short of its declared size,
/// zero entries, an unknown pixel code or a height that is not a power of two; the texture read
/// before stays.
/// Why: a corrupt texture in a plugin must not break one already loaded.
#[test]
fn corrupt_texture_records_fail_and_keep_the_previous_texture() {
    let good = fsh(0x7D, 2, 2, 0, 16);
    let unkeyed = FSHTextureRes::create(TYPE_FSH, IID_IS3D_RES_TEXTURE).unwrap();
    assert!(!unkeyed.serial_read(&*BytesRecord::new(FSH_KEY, good.clone())));
    assert!(!texture_res(TGI { type_id: TYPE_S3D, ..FSH_KEY }).serial_read(&*BytesRecord::new(FSH_KEY, good.clone())));

    let t = texture_res(FSH_KEY);
    assert!(t.serial_read(&*BytesRecord::new(FSH_KEY, good.clone())));
    let loaded = info(&t);
    let mut magic = good.clone();
    magic[3] = b'X';
    let mut no_entries = good.clone();
    no_entries[8..12].copy_from_slice(&0u32.to_le_bytes());
    let bad = [
        magic,
        good[..good.len() - 1].to_vec(),
        good[..15].to_vec(),
        Vec::new(),
        no_entries,
        fsh(0x42, 2, 2, 0, 16),
        fsh(0x7D, 2, 3, 0, 24),
    ];
    for (k, bytes) in bad.into_iter().enumerate() {
        assert!(!t.serial_read(&*BytesRecord::new(FSH_KEY, bytes)), "bad record {k}");
    }
    assert_eq!(info(&t), loaded);
}

// ---------------------------------------------------------------------------------------------
// The sprite-animation resources
// ---------------------------------------------------------------------------------------------

/// The factory makes a sprite animation for its type and its own, persist or unknown id, and a
/// table for its type and the table, persist or unknown id; anything else fails. Each answers its
/// own face and not the other's.
/// Why: the resource manager creates sprite records through this gate.
#[test]
fn sprite_resources_are_made_by_type_and_interface() {
    for iid in [TYPE_SPRITE_ANIM, IID_IGZPERSIST_RESOURCE, 1] {
        let a = create_sprite_anim_resource(TYPE_SPRITE_ANIM, iid).unwrap_or_else(|| panic!("anim {iid:#x}"));
        assert!(a.role::<dyn ResSpriteAnimInterface>().is_some());
        assert!(a.role::<dyn ResSpriteAnimTableInterface>().is_none());
    }
    for iid in [IID_IS3D_RES_SPRITE_ANIM_TABLE, IID_IGZPERSIST_RESOURCE, 1] {
        let t = create_sprite_anim_resource(TYPE_SPRITE_ANIM_TABLE, iid).unwrap_or_else(|| panic!("table {iid:#x}"));
        assert!(t.role::<dyn ResSpriteAnimTableInterface>().is_some());
        assert!(t.role::<dyn ResSpriteAnimInterface>().is_none());
    }
    assert!(create_sprite_anim_resource(TYPE_SPRITE_ANIM, IID_IS3D_RES_SPRITE_ANIM_TABLE).is_none());
    assert!(create_sprite_anim_resource(TYPE_SPRITE_ANIM_TABLE, TYPE_SPRITE_ANIM).is_none());
    assert!(create_sprite_anim_resource(TYPE_S3D, 1).is_none());
    assert!(create_sprite_anim_resource(0, IID_IGZPERSIST_RESOURCE).is_none());
}

/// A sprite resource of `type_id` as the persist face, keyed with group 0x00abcdef, instance `INST`.
fn sprite_res(type_id: u32, key_type: u32) -> Rc<dyn PersistResourceInterface> {
    let r = create_sprite_anim_resource(type_id, IID_IGZPERSIST_RESOURCE).unwrap();
    let p = r.role::<dyn PersistResourceInterface>().unwrap();
    assert!(p.set_key(&TGI { type_id: key_type, group_id: 0x00ab_cdef, instance_id: INST }));
    p
}

/// A serial read under the animation type fills the animation; the interface data is the
/// animation the port face hands out.
/// Why: the sprite draw reads the zoom sprites from this data.
#[test]
fn a_sprite_animation_reads_from_its_record() {
    let p = sprite_res(TYPE_SPRITE_ANIM, TYPE_SPRITE_ANIM);
    let bytes = anim_record([1, 2, 3, 4, 5], [0, 0, 0x2000, 0x2000, 0x3000], 12);
    assert!(sprite_anim_serial_read(&p, &*BytesRecord::new(p.get_key(), bytes)));
    let r = ResSpriteAnimRes::concrete(&p).expect("made by this module");
    let a = ResSpriteAnimPort::anim(&*r);
    assert_eq!((a.frame_count, a.header, a.sprites), (12, [1, 2, 3, 4, 5], [INST, INST, 0x2000, 0x2000, 0x3000]));
    assert_eq!(a.key, p.get_key());
    assert_eq!(r.data().cast_const().cast::<u8>(), Rc::as_ptr(&a).cast::<u8>());
}

/// A serial read under the table type fills the table; the interface data is the raw body.
/// Why: the sprite draw indexes the entries straight out of this body.
#[test]
fn a_sprite_table_reads_from_its_record() {
    let p = sprite_res(TYPE_SPRITE_ANIM_TABLE, TYPE_SPRITE_ANIM_TABLE);
    let bytes = table_record(3);
    assert!(sprite_anim_serial_read(&p, &*BytesRecord::new(p.get_key(), bytes.clone())));
    let r = ResSpriteAnimTableRes::concrete(&p).expect("made by this module");
    let t = ResSpriteAnimTablePort::table(&*r);
    assert_eq!(t.entries(), 3);
    assert_eq!(t.table(), &bytes[4..]);
    assert_eq!(r.data().cast_const().cast::<u8>(), t.table().as_ptr());
}

/// The read refuses a resource without a sprite key type, a resource whose key names the other
/// sprite type, one this module did not make, and corrupt records; the data read before stays.
/// Why: the reader dispatches on the key's type; a mismatch must fail, never cast blindly.
#[test]
fn sprite_reads_refuse_foreign_resources_and_corrupt_records() {
    let anim = anim_record([0; 5], [0, 0, 0x2000, 0x2000, 0x3000], 4);
    let rec = |p: &Rc<dyn PersistResourceInterface>, b: &[u8]| {
        sprite_anim_serial_read(p, &*BytesRecord::new(p.get_key(), b.to_vec()))
    };

    assert!(!rec(&sprite_res(TYPE_SPRITE_ANIM, 0), &anim), "no key type");
    assert!(
        !rec(&sprite_res(TYPE_SPRITE_ANIM, TYPE_SPRITE_ANIM_TABLE), &table_record(2)),
        "an animation keyed as a table"
    );
    assert!(!rec(&sprite_res(TYPE_SPRITE_ANIM_TABLE, TYPE_SPRITE_ANIM), &anim), "a table keyed as an animation");
    let model: Rc<dyn PersistResourceInterface> = model_res(TGI { type_id: TYPE_SPRITE_ANIM, ..KEY });
    assert!(!rec(&model, &anim), "a model resource keyed as an animation");

    let p = sprite_res(TYPE_SPRITE_ANIM, TYPE_SPRITE_ANIM);
    assert!(rec(&p, &anim));
    let loaded = ResSpriteAnimRes::concrete(&p).unwrap().anim();
    assert!(!rec(&p, &anim[..anim.len() - 1]), "a cut record");
    assert!(!rec(&p, &table_record(2)), "a table record");
    assert!(!rec(&p, &[]), "an empty record");
    assert!(Rc::ptr_eq(&loaded, &ResSpriteAnimRes::concrete(&p).unwrap().anim()));

    let t = sprite_res(TYPE_SPRITE_ANIM_TABLE, TYPE_SPRITE_ANIM_TABLE);
    let good = table_record(2);
    assert!(!rec(&t, &good[..good.len() - 1]));
    assert!(!rec(&t, &anim));
    assert!(ResSpriteAnimTableRes::concrete(&t).unwrap().table().data.is_empty(), "the empty table stays");
}
