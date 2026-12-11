//! Covers the `fx_00_helipad` reg-point lookup through `GetAnimInfo` and the position left after the helipad offset is applied.
use super::*;

const ID: [f32; 7] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];

#[test]
fn fresh_res_model_has_no_helipad_reg_point() {
    let res = ::av_scene3d::res_com::ResModelRes::create(0x5ad0_e817, 0x9ad0_e7e3).expect("cS3DResModel");
    let r: Rc<dyn ResModelInterface> = res;
    assert_eq!(res_model_reg_points(&*r, "fx_00_helipad"), None);
}

#[test]
fn no_entry_or_empty_vector_keeps_the_position() {
    let o = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    let p = Vector3 { x: 10.0, y: 20.0, z: 30.0 };
    assert_eq!(helipad_position(None, o, p), p, "find == end");
    assert_eq!(helipad_position(Some(&[]), o, p), p, "begin == end");
}

#[test]
fn first_transform_offset_moves_the_position_back() {
    // Facing kModelFacing (0,0,1): v16 = 1 >= 0.9999, the identity quaternion, d = r.
    let o = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    let p = Vector3 { x: 10.0, y: 20.0, z: 30.0 };
    let first = [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0];
    let got = helipad_position(Some(&[first, ID]), o, p);
    let d = helipad_offset(o, [1.0, 2.0, 3.0]);
    assert_eq!(got, Vector3 { x: 10.0 - d.x, y: 20.0 - d.y, z: 30.0 - d.z });
    assert_eq!(got, Vector3 { x: 9.0, y: 18.0, z: 27.0 });
    // Only the first transform counts.
    assert_eq!(helipad_position(Some(&[ID, first]), o, p), p);
    // Facing -z (v16 <= -0.9999): the half turn about y, x and z flip.
    let back = helipad_position(Some(&[first]), Vector3 { x: 0.0, y: 0.0, z: -1.0 }, p);
    let d2 = helipad_offset(Vector3 { x: 0.0, y: 0.0, z: -1.0 }, [1.0, 2.0, 3.0]);
    assert_eq!(back, Vector3 { x: 10.0 - d2.x, y: 20.0 - d2.y, z: 30.0 - d2.z });
    assert!((d2.x + 1.0).abs() < 1e-5 && (d2.y - 2.0).abs() < 1e-5 && (d2.z + 3.0).abs() < 1e-5, "{d2:?}");
}

#[test]
fn helipad_lookup_is_the_exact_name() {
    use ::av_scene3d::res_model::{AnimInfo, ResModel};
    let m = ResModel {
        key: persist::dbpf::TGI { type_id: 0, group_id: 0, instance_id: 0 },
        vertex_arrays: Vec::new(),
        index_arrays: Vec::new(),
        prim_arrays: Vec::new(),
        materials: RefCell::default(),
        anim: AnimInfo { num_frames: 0, frame_rate: 0, anim_mode: 3, flags: 0, displacement: 0.0, num_meshes: 0 },
        props: Vec::new(),
        reg_points: [(b"fx_00_helipad".to_vec(), vec![[1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0]])].into_iter().collect(),
        meshes: Vec::new(),
    };
    assert_eq!(crate::airplane::reg_points_named(&m, "fx_00_helipad"), Some(vec![[1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0]]));
    assert_eq!(crate::airplane::reg_points_named(&m, "fx_00_Helipad"), None);
}
