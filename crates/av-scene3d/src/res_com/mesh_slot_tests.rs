//! B0304: the `Mesh(i)` slots own their references, like ref-counted handles. They point into the frame's own mesh vector, which the processor swaps in place and the model frame reassigns.
//! Every array here also has a `keep` clone (the `Arrays`), so a count released twice shows up as a wrong count instead of a use after free.
use super::*;
use crate::material::Material;
use crate::model_processor::ModelProcessor;
use crate::res_model::{IndexArray, ModelMesh, PrimitiveArray, PrimitiveData, VertexArray};
use graphic::simgl_help::vertex_format::pack_standard_vertex_format;

struct Arrays {
    va: Arc<VertexArray>,
    ia: Arc<IndexArray>,
    pa: Arc<PrimitiveArray>,
}

/// One triangle in format 2 (stride 20: position, uv), what `SetModel` accepts.
fn arrays() -> Arrays {
    let va = Arc::new(VertexArray {
        format: pack_standard_vertex_format(2),
        stride: 20,
        count: 3,
        data: vec![0; 60],
        bbox: crate::res_model::BoundingBox::EMPTY,
    });
    let ia = Arc::new(IndexArray { indices: vec![0, 1, 2] });
    let pa = Arc::new(PrimitiveArray { prims: vec![PrimitiveData { prim_type: 4, first: 0, count: 3 }] });
    Arrays { va, ia, pa }
}

fn data_of(a: &Arrays) -> ModelData {
    ModelData {
        meshes: vec![ModelMesh {
            vertices: Some(a.va.clone()),
            indices: Some(a.ia.clone()),
            prims: Some(a.pa.clone()),
        }],
        materials: vec![Material::default()],
    }
}

/// A one-frame model resource (`SetModel` refuses two frames or more) holding the arrays.
fn res_of(a: &Arrays) -> Rc<ResModel> {
    let mut r = ResModel::empty(TGI { type_id: TYPE_S3D, group_id: 0, instance_id: 0 });
    r.vertex_arrays = vec![a.va.clone()];
    r.index_arrays = vec![Some(a.ia.clone())];
    r.prim_arrays = vec![a.pa.clone()];
    r.anim.num_frames = 1;
    r.anim.num_meshes = 1;
    Rc::new(r)
}

fn animated(a: &Arrays, res: &Rc<ResModel>) -> Rc<ModelInstanceAnimatedCom> {
    let anim = crate::animated_model::ModelInstanceAnimated::new();
    {
        let mut b = anim.base.borrow_mut();
        b.data = data_of(a);
        b.res_model = Some(res.clone());
    }
    ModelInstanceAnimatedCom::new(anim, None)
}

fn slot_format(mm: &dyn MeshAndMaterialInterface) -> u32 {
    // SAFETY: slot 0 exists and is live while `mm` is borrowed.
    let mesh = unsafe { &*mm.mesh_mut(0) };
    // SAFETY: the slot owns its vertex array (the contract under test).
    unsafe { (*(mesh.vertices as *const VertexArray)).format }
}

/// The slots take one reference per array and give it back on drop.
#[test]
fn slots_own_one_reference_and_release_it() {
    let a = arrays();
    let data = data_of(&a);
    assert_eq!(Arc::strong_count(&a.va), 2);
    let slots = MeshSlots::new(&data);
    // `a` + the frame + the slot + the `synced` copy.
    assert_eq!((Arc::strong_count(&a.va), Arc::strong_count(&a.ia), Arc::strong_count(&a.pa)), (4, 4, 4));
    drop(slots);
    assert_eq!((Arc::strong_count(&a.va), Arc::strong_count(&a.ia), Arc::strong_count(&a.pa)), (2, 2, 2));
}

/// A frame load (other arrays in the frame) assigns every slot again and releases the old
/// references; a call that loaded nothing leaves the slots alone.
#[test]
fn sync_follows_a_frame_load_and_ignores_a_no_op() {
    let (a, b) = (arrays(), arrays());
    let mut data = data_of(&a);
    let mut slots = MeshSlots::new(&data);
    // SAFETY: slot 0 exists and `slots` is alive.
    let f0 = unsafe { (*slots.slot_ptr(0)).vertices };
    slots.sync(&data);
    // SAFETY: as above.
    assert_eq!(unsafe { (*slots.slot_ptr(0)).vertices }, f0, "no frame load: the slot stays");
    data = data_of(&b);
    slots.sync(&data);
    // SAFETY: as above.
    assert_eq!(unsafe { (*slots.slot_ptr(0)).vertices } as *const VertexArray, Arc::as_ptr(&b.va));
    assert_eq!(Arc::strong_count(&a.va), 1, "the old frame's references all released");
    assert_eq!(Arc::strong_count(&b.va), 4);
    data.meshes.clear();
    slots.sync(&data);
    assert!(slots.is_empty());
    assert_eq!(Arc::strong_count(&b.va), 1);
}

/// The red test of B0304: a model-based particle effect's processor on a one-frame animated model, a `SetFrame` to the same frame (which does not reload it), the processor reset, the instance gone.
/// The resource's arrays keep exactly their own references, and the converted array stays in the slot across the no-op `SetFrame` (the meshes are not touched by it).
/// Before the fix the slot borrowed the frame's array, the refresh put it back, and the processor released one count too many: the resource's array was freed under it and a later instance drew a dangling pointer.
#[test]
fn processor_on_animated_instance_keeps_the_resource_arrays_alive() {
    let a = arrays();
    let res = res_of(&a);
    let com = animated(&a, &res);
    let base_va = Arc::strong_count(&a.va);
    let inst: Rc<dyn ModelInstanceInterface> = com.clone();
    let mm: Rc<dyn MeshAndMaterialInterface> = com.clone();
    let mut p = ModelProcessor::new();
    assert!(p.set_model(Some(&inst)));
    assert_eq!(slot_format(&*mm), 10, "SetModel put the converted array in the slot");
    assert_eq!(com.set_frame(0), 2);
    com.do_auto_frame_update(0.0);
    assert_eq!(slot_format(&*mm), 10, "a no-op SetFrame leaves the processor's array");
    assert!(!p.set_model(None));
    assert_eq!(slot_format(&*mm), pack_standard_vertex_format(2), "the saved array is back");
    assert_eq!(Arc::strong_count(&a.va), base_va);
    // The draw's read of the slot (res_mesh_of) is the frame's own array.
    let m = crate::draw_context::res_mesh_of(mm.mesh_mut(0));
    assert!(Arc::ptr_eq(m.vertices.as_ref().unwrap(), &a.va));
    assert!(Arc::ptr_eq(m.prims.as_ref().unwrap(), &a.pa));
    drop(m);
    drop((inst, mm, com));
    assert_eq!(Arc::strong_count(&a.va), 2, "`a` and the resource");
    assert_eq!(Arc::strong_count(&a.ia), 2);
    assert_eq!(Arc::strong_count(&a.pa), 2);
    drop(res);
    assert_eq!(Arc::strong_count(&a.va), 1);
}

/// `ReleaseModel` then the instance gone before the processor: the restore is skipped rather than writing into freed memory, and the slot's converted array goes with the instance.
/// The frame's arrays are not released a second time.
#[test]
fn released_processor_outliving_the_instance_does_not_over_release() {
    let a = arrays();
    let res = res_of(&a);
    let com = ModelInstanceCom::new(ModelInstance::with_data(data_of(&a)), None);
    let inst: Rc<dyn ModelInstanceInterface> = com.clone();
    let mut p = ModelProcessor::new();
    assert!(p.set_model(Some(&inst)));
    p.release_model();
    drop((inst, com));
    drop(p);
    assert_eq!(Arc::strong_count(&a.va), 2, "`a` and the resource");
    drop(res);
    assert_eq!(Arc::strong_count(&a.va), 1);
}

/// The mesh-and-material object's slots are the same contract.
#[test]
fn mesh_and_material_slots_point_at_the_frame_arrays() {
    let a = arrays();
    let com = MeshAndMaterialCom::new(data_of(&a));
    assert_eq!(com.mesh_count(), 1);
    let m = crate::draw_context::res_mesh_of(com.mesh_mut(0));
    assert!(Arc::ptr_eq(m.indices.as_ref().unwrap(), &a.ia));
    drop(m);
    drop(com);
    assert_eq!(Arc::strong_count(&a.va), 1);
}
