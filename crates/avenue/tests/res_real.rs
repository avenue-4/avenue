//! Real data: the 3D model and FSH texture resources of `SimCity_1.dat`, read through the resource manager with the model and texture factories registered in app/reg.rs, and fetched as the model maker and texture binding factory request them.
//! The result is compared with the av_scene3d readers (`ResModel::read` and `FSHTexture::read`) run directly over the record's bytes.
//! Skips without the game installed.

use framework::cast::*;
use framework::object::RoleLookup as _;
use std::rc::Rc;

use av_iface::gz::{PersistDBSegment, PersistResourceManagerInterface};
use av_iface::{MeshAndMaterialInterface, ModelInstanceInterface, ResModelInterface, ResTexture};
use persist::dbpf::{DBPF, TGI};

mod common;

fn game_data(name: &str) -> Option<std::path::PathBuf> {
    common::game_data_dir().map(|d| d.join(name)).filter(|p| p.is_file())
}

fn segment(path: &std::path::Path) -> Rc<dyn PersistDBSegment> {
    let seg = avenue::db_segment::DBSegmentPackedFile::new();
    let seg: Rc<dyn PersistDBSegment> = seg;
    assert!(seg.init());
    seg.set_path(&framework::EngineString::from_str(path.to_str().unwrap()));
    assert!(seg.open(true, false), "open {}", path.display());
    seg
}

fn register(rm: &dyn PersistResourceManagerInterface, clsid: u32, type_id: u32) {
    let make = avenue::com::classes_misc::factory(clsid).expect("GZCOM class");
    let obj = make();
    let f = std::rc::Rc::<dyn av_iface::Object>::from(obj)
        .role::<dyn persist::iface::PersistResourceFactory>()
        .expect("cIGZPersistResourceFactory face");
    assert!(rm.register_object_factory(clsid, type_id, Some(&f)));
}

/// The texture-binding service `GetModelFrame` asks for (0x1ac0e11a, 0xfac0e219): not Init'ed, so
/// every binding lookup gives nothing (no driver in a test).
fn install_texture_binding_service() {
    let tbf = av_scene3d::com::TextureBindingFactoryCom::new();
    let face: Rc<dyn av_iface::TextureBindingFactoryInterface> = tbf;
    av_iface::prelude::ctx().add_service_face_any(0x1ac0_e11a, 0xfac0_e219, face);
}

fn get<T: framework::object::InterfaceId + ?Sized>(
    rm: &Rc<dyn PersistResourceManagerInterface>,
    key: &TGI,
    iid: u32,
) -> Option<Rc<T>> {
    let mut out = None;
    if !rm.get_resource(key, iid, &mut out, 0, None) {
        return None;
    }
    out.and_then(|b| b.role::<T>())
}

#[test]
fn models_and_fsh_textures_through_the_resource_manager() {
    // The models are in SimCity_1.dat, the FSH textures in SimCity_2.dat.
    let (Some(path), Some(path2)) = (game_data("SimCity_1.dat"), game_data("SimCity_2.dat")) else {
        eprintln!("SimCity_1.dat/SimCity_2.dat ausentes: pulado");
        return;
    };
    let rm = persist::resource_manager::PersistResourceManagerImpl::new();
    let rm: Rc<dyn PersistResourceManagerInterface> = rm;
    assert!(rm.register_db_segment(&segment(&path)));
    assert!(rm.register_db_segment(&segment(&path2)));
    // app/reg.rs: (0x3ab50e2a, 0x7ab50e44), (0xfad0f0b6, 0x5ad0e817).
    register(&*rm, 0x3ab5_0e2a, 0x7ab5_0e44);
    register(&*rm, 0xfad0_f0b6, 0x5ad0_e817);
    install_texture_binding_service();

    let mut file = std::fs::File::open(&path).unwrap();
    let dbpf = DBPF::read(&mut file).unwrap();
    let pick = |t: u32| dbpf.entries.iter().filter(move |e| e.tgi.type_id == t).take(40).cloned().collect::<Vec<_>>();

    // Models: the ResModelInterface face, its key, bounds, frame 0 and an instance.
    let models = pick(0x5ad0_e817);
    assert!(!models.is_empty());
    let mut loaded = 0;
    for e in &models {
        let data = dbpf.read_entry(&mut file, e).unwrap();
        let direct = av_scene3d::res_model::ResModel::read(e.tgi, &data);
        let res = get::<dyn ResModelInterface>(&rm, &e.tgi, 0x9ad0_e7e3);
        assert_eq!(res.is_some(), direct.is_some(), "{:?}", e.tgi);
        let (Some(res), Some(direct)) = (res, direct) else { continue };
        loaded += 1;
        let pr = framework::object::RoleLookup::role::<dyn persist::iface::PersistResourceInterface>(&res)
            .expect("cIGZPersistResource 0x456b8f1d");
        assert_eq!(pr.get_key(), e.tgi);
        let mut b = av_iface::BoundingBox::default();
        res.get_model_bounds(&mut b);
        let d = direct.model_bounds();
        assert_eq!(
            [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z],
            [d.min[0], d.min[1], d.min[2], d.max[0], d.max[1], d.max[2]]
        );
        // SAFETY: `res` is a live resource; `get_anim_info` returns a pointer into it that outlives `anim`.
        let anim = unsafe { av_scene3d::res_com::anim_info_of(res.get_anim_info()) };
        assert_eq!(*anim, direct.anim);
        if direct.anim.num_frames == 0 {
            continue;
        }
        let mut mm: Option<Rc<dyn MeshAndMaterialInterface>> = None;
        assert!(res.get_mesh_and_material(0, &mut mm));
        let mm = mm.unwrap();
        let mut frame = av_scene3d::res_model::ModelData::default();
        assert!(direct.get_model_frame(0, &mut frame, &av_scene3d::texture_binding::TextureBindingFactory::new()));
        assert_eq!(mm.mesh_count().wrap::<usize>(), frame.meshes.len());
        let mut inst: Option<Rc<dyn ModelInstanceInterface>> = None;
        assert!(res.get_model_instance(0, &mut inst));
        let inst = inst.unwrap();
        assert!(Rc::ptr_eq(&inst.get_res_model().unwrap(), &res));
        // A new model instance starts with draw attributes `[0, 1.0f32 x4]`: the first is zero and the next four are 1.0.
        assert_eq!(inst.get_draw_attributes()[1..], [0x3f80_0000; 4]);
        let mut ib = av_iface::BoundingBox::default();
        inst.get_bounds(&mut ib);
        assert_eq!(ib, b);
    }
    assert!(loaded > 0, "no model loaded");

    // Textures: the texture resource and its texture buffer info.
    let mut file = std::fs::File::open(&path2).unwrap();
    let dbpf = DBPF::read(&mut file).unwrap();
    let textures = dbpf.entries.iter().filter(|e| e.tgi.type_id == 0x7ab5_0e44).take(40).cloned().collect::<Vec<_>>();
    assert!(!textures.is_empty());
    let mut loaded = 0;
    for e in &textures {
        let data = dbpf.read_entry(&mut file, e).unwrap();
        let direct = av_scene3d::fsh_texture::FSHTexture::read(e.tgi, &data, false);
        let res = get::<dyn ResTexture>(&rm, &e.tgi, 0x1ab5_0c3f);
        assert_eq!(res.is_some(), direct.is_some(), "{:?}", e.tgi);
        let (Some(res), Some(direct)) = (res, direct) else { continue };
        loaded += 1;
        // SAFETY: `res` is a live texture resource; `get_buf_info` points at its buffer info, valid while `res` lives.
        let info = unsafe { &*res.get_buf_info() };
        let d = direct.buf_info();
        assert_eq!(
            (info.frames, info.levels, info.width, info.height, info.format, info.data_type),
            (d.frames, d.levels, d.width, d.height, d.format, d.data_type)
        );
        assert_eq!(info.level_data, d.level_data);
    }
    assert!(loaded > 0, "no texture loaded");
    av_iface::prelude::ctx().clear_services();
}
