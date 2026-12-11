//! `NetworkOccupantModelInstanceCom` is a COM object. Its constructor, its Init step through the 3D resource model interface, and the Prelight and `FlipAndLight` steps are covered here. The processor calls back into the object during these steps, and the views remain the meshes.
use super::*;
use crate::fakes::FakeLightingManagerInterface;
use crate::network_occupant_with_pre_built_model::PreBuiltModelInstance;
use ::av_scene3d::res_model::{IndexArray, ModelMesh, PrimitiveArray, VertexArray};
use av_iface::prelude::ctx;
use framework::object::RoleLookup;
use std::sync::Arc;

/// A ResModelInterface whose frame is one format-2 triangle (or fails).
struct Res {
    ok: bool,
    calls: Cell<u32>,
}
impl Object for Res {}
impl ResModelInterface for Res {
    fn get_anim_info(&self) -> *mut av_iface::AnimInfo {
        unreachable!("GetAnimInfo")
    }
    fn get_model_instance(&self, _a0: u32, _a1: &mut Option<Rc<dyn ModelInstanceInterface>>) -> bool {
        unreachable!("GetModelInstance")
    }
    fn get_model_instance_animated(&self, _a0: u32, _a1: &mut Option<Rc<dyn ModelInstanceAnimatedInterface>>) -> bool {
        unreachable!("GetModelInstance (animated)")
    }
    fn get_mesh_and_material(&self, _a0: u32, _a1: &mut Option<Rc<dyn MeshAndMaterialInterface>>) -> bool {
        unreachable!("GetMeshAndMaterial")
    }
    fn get_model_bounds(&self, out_bounding_box: &mut av_iface::BoundingBox) {
        out_bounding_box.min = Vector3 { x: -1.0, y: 0.0, z: -2.0 };
        out_bounding_box.max = Vector3 { x: 3.0, y: 4.0, z: 5.0 };
    }
    fn get_model_frame(&self, frame_index: u32, out_model_data: &mut av_iface::ModelData) -> bool {
        assert_eq!(frame_index, 0);
        self.calls.set(self.calls.get() + 1);
        if !self.ok {
            return false;
        }
        let d = out_model_data;
        let fmt = ::graphic::simgl_help::vertex_format::pack_standard_vertex_format(2);
        let v: [f32; 15] = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0];
        d.meshes = vec![ModelMesh {
            vertices: Some(Arc::new(VertexArray {
                format: fmt,
                stride: 20,
                count: 3,
                data: v.iter().flat_map(|x| x.to_le_bytes()).collect(),
                bbox: ::av_scene3d::res_model::BoundingBox::EMPTY,
            })),
            indices: Some(Arc::new(IndexArray { indices: vec![0, 1, 2] })),
            prims: Some(Arc::new(PrimitiveArray { prims: vec![PrimitiveData { prim_type: 0, first: 0, count: 3 }] })),
        }];
        d.materials = vec![::av_scene3d::material::Material::default()];
        true
    }
}

fn res(ok: bool) -> Rc<dyn ResModelInterface> {
    Rc::new(Res { ok, calls: Cell::new(0) })
}

/// The views point at the meshes' arrays.
fn views_match(m: &NetworkOccupantModelInstanceCom) -> bool {
    let inst = m.inst.borrow();
    let views = m.views.borrow();
    views.len() == inst.base.data.meshes.len()
        && views.iter().zip(inst.base.data.meshes.iter()).all(|(v, d)| {
            v.vertices as *const VertexArray == Arc::as_ptr(d.vertices.as_ref().unwrap())
                && v.indices as *const IndexArray == Arc::as_ptr(d.indices.as_ref().unwrap())
                && v.primitives as *const PrimitiveArray == Arc::as_ptr(d.prims.as_ref().unwrap())
        })
}

#[test]
fn new_is_a_com_object() {
    let m = NetworkOccupantModelInstanceCom::new();
    assert!(m.clone().by_id(IID_IS3_D_MODEL_INSTANCE).is_some());
    // The processor's way: the MeshAndMaterialInterface face is the Rc.
    let mm = m.as_mesh_and_material();
    assert_eq!(mm.map(|f| f.mesh_count()), Some(0));
    assert!(m.clone().by_id(0x1234).is_none());
    assert!(m.role::<dyn ModelInstanceInterface>().is_some());
    assert!(m.get_res_model().is_none());
    assert!(std::ptr::addr_eq(Rc::as_ptr(&m.as_model_instance()), Rc::as_ptr(&m)));
    // The occupant's `new NetworkOccupantModelInstance` hands it out.
    let occ = crate::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_pre_built();
    assert!(
        crate::network_occupant_with_pre_built_model::NetworkOccupantBase::pre_built_new_model_instance(&*occ)
            .is_some()
    );
}

#[test]
fn init_reads_the_frame_and_the_bounds() {
    let m = NetworkOccupantModelInstanceCom::new();
    assert!(!m.init(&res(false), 0));
    assert!(m.get_res_model().is_some());
    assert_eq!(m.mesh_count(), 0);
    let r = res(true);
    assert!(m.init(&r, 0));
    assert!(std::ptr::addr_eq(Rc::as_ptr(&m.get_res_model().unwrap()), Rc::as_ptr(&r)));
    assert_eq!(m.mesh_count(), 1);
    assert!(views_match(&m));
    let mut bb = av_iface::BoundingBox::default();
    m.get_bounds(&mut bb);
    assert_eq!((bb.min.x, bb.min.z, bb.max.y, bb.max.z), (-1.0, -2.0, 4.0, 5.0));
    // Init again with the same resource: GetModelFrame again, the face kept.
    assert!(m.init(&r, 0));
    assert_eq!(m.mesh_count(), 1);
}

#[test]
fn prelight_and_flip_and_light() {
    let lm = FakeLightingManagerInterface::new("lm");
    ctx().set_lighting_manager(Some(lm.clone() as Rc<dyn LightingManagerInterface>));
    let m = NetworkOccupantModelInstanceCom::new();
    assert!(m.init(&res(true), 0));
    let orig = m.inst.borrow().base.data.meshes[0].vertices.clone().unwrap();
    m.prelight();
    // The processor's format-10 copy (stride 24, colour 0xffffffff) is now the mesh's array.
    let lit = m.inst.borrow().base.data.meshes[0].vertices.clone().unwrap();
    assert!(!Arc::ptr_eq(&orig, &lit));
    assert_eq!((lit.format, lit.stride, lit.count), (10, 24, 3));
    assert_eq!(&lit.data[12..16], &[0xff; 4]);
    assert!(views_match(&m));
    drop(lit);
    m.flip_and_light(true);
    assert_eq!(lm.count("GetVertexColors"), 1);
    // Flipped: the indices reversed; the processor released the model (no cycle left).
    assert_eq!(m.inst.borrow().base.data.meshes[0].indices.as_ref().unwrap().indices, vec![2, 1, 0]);
    assert!(m.inst.borrow().processor.model.is_none());
    assert!(views_match(&m));
    // Dropping the object gives back every vertex reference the views held.
    let arr = m.inst.borrow().base.data.meshes[0].vertices.clone().unwrap();
    assert_eq!(Rc::strong_count(&m), 1);
    drop(m);
    assert_eq!(Arc::strong_count(&arr), 1);
    ctx().set_lighting_manager(None);
}

#[test]
fn deform_and_clip_keep_the_views() {
    let m = NetworkOccupantModelInstanceCom::new();
    assert!(m.init(&res(true), 0));
    let o = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    let plane = Vector3 { x: 0.0, y: 0.0, z: 2.0 };
    m.deform(0, false, &plane, &plane, &o, false);
    assert!(views_match(&m));
    // y raised by the plane's constant: (dz * 0 + dx * 0) + 2 + y.
    let y = m.inst.borrow().base.data.meshes[0].vertices.as_ref().unwrap().position(0)[1];
    assert_eq!(y, 2.0);
    m.clip(&Vector3 { x: -10.0, y: 3.0, z: -10.0 }, &Vector3 { x: 10.0, y: 10.0, z: 10.0 }, true);
    assert!(views_match(&m));
}
