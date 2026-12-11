//! Behaviour tests of the 3D models the game ships (type `0x5AD0E817`, group `0xBADB57F1`) as read by the model factory and handed out by the resource manager, through the test facade (av_testkit's World over the game's .dat files); the inventory is tests/BEHAVIOURS.md.
//! The data facts (counts, frame tables, boxes) were read from the records' bytes in the layout the reader expects: 3DMD, HEAD (1.5), VERT (per group u16, count u16, format u32, then `StandardVFStride(format)` bytes per vertex), INDX, PRIM, MATS, ANIM (frames u16, rate u16, mode u16, flags u32, displacement f32, mesh count u16, then per mesh its name and one (vertex, index, prim, material) i16 quadruple per frame). The boxes are the min/max of each group's positions and, for the model, their union over every frame (`GetModelBounds`).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use av_scene3d::res_com::{ResModelPort, ResModelRes};
use av_scene3d::res_model::{IID_IS3D_RES_MODEL, ResModel, TYPE_S3D, VertexArray};
use av_testkit::api::*;
use av_testkit::dat::BytesRecord;
use av_testkit::original;
use framework::cast::*;

const MODEL_GROUP: u32 = 0xbadb_57f1;
const FSH: u32 = 0x7ab5_0e44;
/// The texture-binding factory's own group ID, used as the group in its texture lookup key.
const TEXTURE_GROUP: u32 = 0x1abe_787d;
/// The texture the model frame falls back to when a material's texture is missing (`133775872`).
const FALLBACK_TEXTURE: u32 = 0x07f9_4200;
/// SysServPtr<TextureBindingFactoryInterface>: the service `GetModelFrame` asks for.
const SID_TEXTURE_BINDING_FACTORY: u32 = 0x1ac0_e11a;

/// The animated flatbed truck (79 frames, 5 meshes, 143 vertex groups).
const FLATBED: u32 = 0x1efb_0005;
/// The animated tank (45 frames, 2 meshes that keep their groups in every frame).
const TANK: u32 = 0x112e_0000;
/// The one-frame flatbed (4 meshes).
const FLATBED_STILL: u32 = 0x1f03_0005;

/// The vertex group of the flatbed's mesh 3 ("17 - Default") in each of the 79 frames: it runs
/// forward, then plays some groups again backwards (61 -> 60, 63 -> 58...).
const FLATBED_MESH3: [i16; 79] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32,
    33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61,
    62, 63, 60, 64, 58, 57, 56, 65, 66, 53, 52, 51, 67, 68, 48, 47, 69, 70, 71, 72,
];

/// What every `GetBinding` of the texture-binding service asked, in order; none is found.
struct NoTextures {
    asked: RefCell<Vec<(u32, u32, u32)>>,
}

impl Object for NoTextures {
    framework::interfaces! { NoTextures { dyn TextureBindingFactoryInterface, dyn Object } }
}

impl FakeTextureBindingFactoryInterface for NoTextures {
    fn get_binding_by_key(&self, key: &PersistResourceKey) -> Option<Rc<TextureBindingRef>> {
        self.asked.borrow_mut().push((key.type_id, key.group_id, key.instance_id));
        None
    }
}

fn read_model(key: &PersistResourceKey, bytes: &[u8]) -> Option<Rc<dyn Object>> {
    let r = ResModelRes::create(key.type_id, IID_IS3D_RES_MODEL)?;
    PersistResourceInterface::set_key(&*r, key);
    r.serial_read(&*BytesRecord::new(*key, bytes.to_vec())).then_some(())?;
    Some(r)
}

/// `SimCity_1.dat` (every 3D model of the game is there) with ResModelFactory for the 3D type
/// and a texture-binding service that finds nothing.
fn world() -> Option<(World, Rc<NoTextures>)> {
    let dat = Dat::File("SimCity_1.dat");
    if !dat.installed() {
        return None;
    }
    let textures = Rc::new(NoTextures { asked: RefCell::default() });
    let w = World::builder()
        .resources(dat)
        .resource_factory(TYPE_S3D, read_model)
        .service::<dyn TextureBindingFactoryInterface>(SID_TEXTURE_BINDING_FACTORY, textures.clone())
        .build();
    Some((w, textures))
}

fn res_model(w: &World, instance: u32) -> Rc<dyn ResModelInterface> {
    w.get_resource::<dyn ResModelInterface>(TYPE_S3D, MODEL_GROUP, instance).expect("the shipped model loads")
}

/// The model data behind the ResModelInterface face (the port's concrete face).
fn data_of(res: &Rc<dyn ResModelInterface>) -> Rc<ResModel> {
    res.role::<dyn ResModelPort>().expect("the port's model face").model()
}

fn name(n: &[u8]) -> &str {
    std::str::from_utf8(n).unwrap().trim_end_matches('\0')
}

fn bounds(res: &dyn ResModelInterface) -> ([f32; 3], [f32; 3]) {
    let mut b = BoundingBox::default();
    res.get_model_bounds(&mut b);
    ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z])
}

/// The vertex array the slot `i` of a MeshAndMaterialInterface points at.
fn slot_vertices(mm: &dyn MeshAndMaterialInterface, i: u32) -> *const VertexArray {
    // SAFETY: Mesh(i) is an interior pointer of the live instance.
    unsafe { (*mm.mesh_mut(i)).vertices as *const VertexArray }
}

/// Behaviour: a shipped animated vehicle model loads with its groups, materials, frames and meshes as the record has them.
/// The reader parses the VERT, INDX, PRIM and MATS groups, then ANIM; a mesh whose frame table is in range is kept.
/// Why: the automata draw these frames; a group or frame off by one draws the wrong truck part.
#[test]
fn a_vehicle_model_loads_with_its_frames_and_meshes() {
    original!("cS3DResModelFactory::SerialRead", "VERT, INDX, PRIM, MATS, ANIM in order");
    let Some((w, _)) = world() else { return };
    let m = data_of(&res_model(&w, FLATBED));
    assert_eq!(
        (m.vertex_arrays.len(), m.index_arrays.len(), m.prim_arrays.len(), m.materials.borrow().len()),
        (143, 5, 5, 5)
    );
    let a = m.anim_info();
    assert_eq!(
        (a.num_frames, a.frame_rate, a.anim_mode, a.flags, a.displacement, a.num_meshes),
        (79, 30, 3, 0, 0.0, 5)
    );
    let names: Vec<&str> = m.meshes.iter().map(|s| name(&s.name)).collect();
    assert_eq!(names, ["flat_bed", "flat_bedXnormal", "shadow", "17 - Default", "headlights"]);
    let first_vertex_array = &m.vertex_arrays[0];
    assert_eq!(
        (first_vertex_array.format, first_vertex_array.stride, first_vertex_array.count),
        (0x8000_4001, 20, 117)
    );
    assert_eq!(first_vertex_array.bbox.min, [-1.341_459_6, 0.018_670_44, -4.394_866_5]);
    assert_eq!(first_vertex_array.bbox.max, [1.341_459_4, 2.530_032_2, 3.127_420_4]);
    let indices: Vec<usize> = m.index_arrays.iter().map(|i| i.as_ref().map_or(0, |i| i.indices.len())).collect();
    assert_eq!(indices, [240, 36, 6, 168, 24]);
    let prims: Vec<(u32, u32, u32)> =
        m.prim_arrays.iter().map(|p| (p.prims[0].prim_type, p.prims[0].first, p.prims[0].count)).collect();
    assert_eq!(prims, [(0, 0, 240), (0, 0, 36), (0, 0, 6), (0, 0, 168), (0, 0, 24)]);
    let mesh3: Vec<i16> = m.meshes[3].frames.iter().map(|f| f.vertex).collect();
    assert_eq!(mesh3, FLATBED_MESH3);
    assert!(m.meshes[3].frames.iter().all(|f| (f.index, f.prim, f.material) == (3, 3, 3)));
    assert!(m.meshes[0].frames.iter().all(|f| (f.vertex, f.index, f.prim, f.material) == (0, 0, 0, 0)));
    assert_eq!(m.meshes[4].frames[78].vertex, 142, "the headlights' last group is the last one");
}

/// Behaviour: `GetModelBounds` is the union of the vertex-group boxes every mesh uses in every frame, not only the first frame's.
/// It is computed over frames x meshes, skipping empty boxes, taking the min/max per axis.
/// Why: the culling and picking box of a moving vehicle must hold all its frames (the flatbed's animated parts reach 61 m up and 24 m back; its first frame is 4.4 m long).
#[test]
fn model_bounds_cover_every_frame() {
    original!("cS3DResModel::GetModelBounds", "the union over every frame and mesh");
    let Some((w, _)) = world() else { return };
    assert_eq!(
        bounds(&*res_model(&w, FLATBED)),
        ([-2.518_876_8, 0.018_670_44, -24.638_815], [2.891_158, 61.335_4, 19.777_292])
    );
    // The tank's two meshes keep groups 0 and 1 in all 45 frames: the union of those two boxes.
    let tank = res_model(&w, TANK);
    assert_eq!(data_of(&tank).anim_info().num_frames, 45);
    assert_eq!(bounds(&*tank), ([-2.349_108_5, -1.788_139_3e-7, -4.607_388_5], [2.368_116, 1.550_121, 4.675_886]));
}

/// Behaviour: a frame binds its materials' textures on first use, asking the texture-binding service by texture ID (group `0x1ABE787D`), then with the model's group, then the fallback texture `0x07F94200`; after the fallback the layer's ID is cleared, so later frames ask nothing.
/// The binding service is keyed by the tuple `{0x7AB50E44, 0x1ABE787D, id}`.
/// Why: a model whose texture is missing draws with the debug texture once, without a lookup per frame per mesh.
#[test]
fn a_frame_binds_its_textures_in_the_originals_order() {
    original!("cS3DResModel::GetModelFrame", "texture by ID, by the model's group, then the fallback");
    original!("cS3DTextureBindingFactory::GetBinding", "the key {0x7AB50E44, 0x1ABE787D, id}");
    let Some((w, textures)) = world() else { return };
    let res = res_model(&w, FLATBED);
    let mut inst = None;
    assert!(res.get_model_instance_animated(0, &mut inst));
    let inst = inst.unwrap();
    // The five materials' layer-0 textures, one lookup chain per material.
    let mut want = Vec::new();
    for id in [0x1066_0000, 0x1066_0000, 0x1066_0002, 0x0a5c_d86a, 0x09c6_cc22] {
        want.extend([(FSH, TEXTURE_GROUP, id), (FSH, MODEL_GROUP, id), (FSH, TEXTURE_GROUP, FALLBACK_TEXTURE)]);
    }
    assert_eq!(*textures.asked.borrow(), want);
    let mm = inst.as_mesh_and_material().expect("cIS3DMeshAndMaterial");
    // SAFETY: Material(i) of the live instance.
    assert_eq!(unsafe { (*mm.material_mut(0)).layers[0].texture_id }, 0, "the layer's ID cleared");
    textures.asked.borrow_mut().clear();
    assert_eq!(inst.set_frame(1), 2);
    assert!(textures.asked.borrow().is_empty(), "the next frame asks nothing");
}

/// Behaviour: `SetFrame` loads the frame's arrays into the instance's meshes, and the resource's arrays outlive every instance (the slots own one reference each, released on the next frame and when the instance goes).
/// The slots own references rather than borrowing the arrays (see B0304).
/// Why: the traffic plays these frames for minutes; a count off by one frees a group under the resource and the next truck draws freed memory.
#[test]
fn frame_changes_keep_the_resource_arrays_alive() {
    original!("cS3DModelInstanceAnimated::SetFrame", "GetModelFrame of a new frame");
    original!("cS3DMeshAndMaterial::Mesh", "the frame's own mesh vector");
    let Some((w, _)) = world() else { return };
    let res = res_model(&w, FLATBED);
    let m = data_of(&res);
    let counts = || m.vertex_arrays.iter().map(Arc::strong_count).collect::<Vec<_>>();
    let base = counts();
    assert!(base.iter().all(|&c| c == 1), "only the resource holds its arrays");
    {
        let mut inst = None;
        assert!(res.get_model_instance_animated(0, &mut inst));
        let inst = inst.unwrap();
        let mm = inst.as_mesh_and_material().expect("cIS3DMeshAndMaterial");
        assert_eq!(inst.get_frame_count(), 79);
        for (f, &g) in FLATBED_MESH3.iter().enumerate() {
            assert_eq!(inst.set_frame(f.trunc::<i32>()), 2);
            assert_eq!(inst.get_frame(), f.trunc::<i32>());
            assert_eq!(slot_vertices(&*mm, 3), Arc::as_ptr(&m.vertex_arrays[g.wrap::<usize>()]), "frame {f}");
            assert_eq!(slot_vertices(&*mm, 0), Arc::as_ptr(&m.vertex_arrays[0]));
        }
        // Past the last frame: GetModelFrame fails, SetFrame is 0 and the frame stays.
        assert_eq!(inst.set_frame(79), 0);
        assert_eq!(inst.get_frame(), 78);
        // A second instance of the same resource shares the arrays.
        let mut other = None;
        assert!(res.get_model_instance_animated(5, &mut other));
        let omm = other.unwrap().as_mesh_and_material().unwrap();
        assert_eq!(slot_vertices(&*omm, 3), Arc::as_ptr(&m.vertex_arrays[8]));
    }
    assert_eq!(counts(), base, "every reference the instances took was given back");
    // The resource's data is intact.
    assert_eq!(m.vertex_arrays[3].count, 58);
}

/// Behaviour: the model processor refuses an animated instance of two frames or more, and on a one-frame model swaps each mesh's vertex array for a converted copy (format 10, 24-byte records) and puts the resource's back when it lets go.
/// Why: the processor lights and deforms its own copy; the shared resource arrays must never be written or released by it (B0304).
#[test]
fn the_processor_converts_a_copy_and_gives_the_resource_back() {
    original!("cS3DModelProcessor::SetModel", "animated >= 2 frames refused; format-2 meshes converted");
    original!("cS3DModelProcessor::~cS3DModelProcessor", "the saved arrays back in the meshes");
    let Some((w, _)) = world() else { return };
    let animated = res_model(&w, FLATBED);
    let mut inst = None;
    assert!(animated.get_model_instance_animated(0, &mut inst));
    let inst: Rc<dyn ModelInstanceInterface> = inst.unwrap().role::<dyn ModelInstanceInterface>().unwrap();
    let mut p = av_scene3d::model_processor::ModelProcessor::new();
    assert!(!p.set_model(Some(&inst)), "79 frames: refused");

    let still = res_model(&w, FLATBED_STILL);
    let m = data_of(&still);
    assert_eq!(m.anim_info().num_frames, 1);
    let counts = || m.vertex_arrays.iter().map(Arc::strong_count).collect::<Vec<_>>();
    let base = counts();
    {
        let mut one = None;
        assert!(still.get_model_instance(0, &mut one));
        let one = one.unwrap();
        let mm = one.as_mesh_and_material().unwrap();
        assert_eq!(mm.mesh_count(), 4);
        // The group each mesh draws in the model's one frame.
        let group = |i: u32| &m.vertex_arrays[m.meshes[i as usize].frames[0].vertex.wrap::<usize>()];
        let mut p = av_scene3d::model_processor::ModelProcessor::new();
        assert!(p.set_model(Some(&one)));
        for i in 0..4 {
            // SAFETY: the slot's array lives while the instance does.
            let va = unsafe { &*slot_vertices(&*mm, i) };
            assert_ne!(slot_vertices(&*mm, i), Arc::as_ptr(group(i)));
            assert_eq!((va.format, va.stride), (10, 24), "mesh {i}: the converted copy");
            assert_eq!(va.count, group(i).count);
            // Position kept, 0xFFFFFFFF, then the uv (the 24-byte record of SetModel).
            assert_eq!(&va.data[0..12], &group(i).data[0..12]);
            assert_eq!(&va.data[12..16], &[0xff; 4]);
            assert_eq!(&va.data[16..24], &group(i).data[12..20]);
        }
        drop(p);
        for i in 0..4 {
            assert_eq!(slot_vertices(&*mm, i), Arc::as_ptr(group(i)), "mesh {i} given back");
        }
    }
    assert_eq!(counts(), base);
    assert_eq!(m.vertex_arrays[0].format, 0x8000_4001, "the resource's array was not touched");
}

/// Behaviour: `GetModelInstance` of a frame the model does not have fails and hands out nothing; an instance's `GetBounds` is its resource's `GetModelBounds`, cached.
/// Asking for a frame at or past the frame count fails: the new instance is released and the output is left untouched.
/// Why: the model maker asks frame 0 of every building; a model with no frames must not give a half-built instance.
#[test]
fn an_instance_needs_a_frame_and_takes_the_models_bounds() {
    original!("cS3DResModel::GetModelInstance", "GetModelFrame failing releases the instance");
    original!("cS3DModelInstance::GetBounds", "the resource's GetModelBounds, cached");
    let Some((w, _)) = world() else { return };
    let still = res_model(&w, FLATBED_STILL);
    let mut out = None;
    assert!(!still.get_model_instance(1, &mut out));
    assert!(out.is_none());
    assert!(still.get_model_instance(0, &mut out));
    let mut b = BoundingBox::default();
    out.unwrap().get_bounds(&mut b);
    assert_eq!(([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]), bounds(&*still));
    let truck = res_model(&w, FLATBED);
    let mut anim = None;
    assert!(!truck.get_model_instance_animated(79, &mut anim), "79 frames: 0..78");
    assert!(anim.is_none());
}

/// Behaviour: a model still loaded hands its next instances the textures its first instance bound: a second instance, made after the first is gone, asks the texture-binding service nothing.
/// The binding is kept on the resource's material layer (and the ID cleared after the fallback), not on the instance.
/// Why: B0444; a zoom change rebuilds every occupant's instances (`RemoveModels`/`AddModels`), so going back to a zoom whose models are still loaded must not look a texture up again.
#[test]
fn a_new_instance_of_a_loaded_model_binds_no_texture_again() {
    original!("cS3DResModel::GetModelFrame", "the binding lives on the resource's material");
    let Some((w, textures)) = world() else { return };
    let res = res_model(&w, FLATBED);
    let mut first = None;
    assert!(res.get_model_instance_animated(0, &mut first));
    assert!(!textures.asked.borrow().is_empty(), "the first instance binds");
    drop(first);
    textures.asked.borrow_mut().clear();
    let mut again = None;
    assert!(res.get_model_instance_animated(0, &mut again));
    assert!(again.is_some());
    assert!(textures.asked.borrow().is_empty(), "the zoom return asks nothing");
}
