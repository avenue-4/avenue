//! Looks up the reg point named `fx_00_skywriting` in the model's map through `GetAnimInfo`.
use super::*;
use ::av_scene3d::res_model::{AnimInfo, ResModel};

fn model(points: &[(&str, Vec<[f32; 7]>)]) -> ResModel {
    ResModel {
        key: persist::dbpf::TGI { type_id: 0, group_id: 0, instance_id: 0 },
        vertex_arrays: Vec::new(),
        index_arrays: Vec::new(),
        prim_arrays: Vec::new(),
        materials: RefCell::default(),
        anim: AnimInfo { num_frames: 0, frame_rate: 0, anim_mode: 3, flags: 0, displacement: 0.0, num_meshes: 0 },
        props: Vec::new(),
        reg_points: points.iter().map(|(k, v)| (k.as_bytes().to_vec(), v.clone())).collect(),
        meshes: Vec::new(),
    }
}

#[test]
fn reg_points_find_is_an_exact_byte_match() {
    let a = [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0];
    let b = [4.0, 5.0, 6.0, 0.0, 0.0, 0.0, 1.0];
    let m = model(&[("fx_00_skywriting", vec![a, b]), ("fx_00_other", vec![b])]);
    assert_eq!(reg_points_named(&m, "fx_00_skywriting"), Some(vec![a, b]));
    assert_eq!(reg_points_named(&m, "FX_00_SKYWRITING"), None, "std::less<cRZString> is case-sensitive");
    assert_eq!(reg_points_named(&m, "fx_00_sky"), None);
    assert_eq!(reg_points_named(&model(&[]), "fx_00_skywriting"), None);
    // An entry with an empty vector is found (Init then skips it: begin == end).
    let e = model(&[("fx_00_skywriting", vec![])]);
    assert_eq!(reg_points_named(&e, "fx_00_skywriting"), Some(vec![]));
}

#[test]
fn res_model_reg_points_goes_through_get_anim_info() {
    let res = ::av_scene3d::res_com::ResModelRes::create(0x5ad0_e817, 0x9ad0_e7e3).expect("cS3DResModel");
    let r: Rc<dyn ResModelInterface> = res;
    assert_eq!(res_model_reg_points(&*r, "fx_00_skywriting"), None, "a fresh model has no reg points");
}
