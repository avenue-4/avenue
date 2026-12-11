//! Fast paths of the live-play occupant cache: the compare-based [`PortPristine::restore`] and the transform memo of [`ModelMaker::port_emit_shadow`]. Both must leave exactly the state, and make exactly the `AddShadow` calls, that the full rebuild makes.
use super::*;
use av_testkit::occupants::FakeOccupant;

fn res_model() -> Rc<dyn ResModelInterface> {
    ::av_scene3d::res_com::ResModelRes::create(
        ::av_scene3d::res_model::TYPE_S3D,
        ::av_scene3d::res_model::IID_IS3D_RES_MODEL,
    )
    .expect("a cS3DResModel")
}

/// A fresh instance as `GetModelInstance` hands it out: two meshes, material 0 with a texture
/// binding on layer 0 and layer scale 0.0 (so a -0.0 write is a real change), material 1 plain.
fn fresh(binding: &::av_scene3d::texture_binding::TextureBindingRef) -> Rc<dyn ModelInstanceInterface> {
    let mut m0 = ::av_scene3d::material::Material { layer_count: 1, ..::av_scene3d::material::Material::default() };
    m0.layers[0].texture_id = 7;
    m0.layers[0].binding = Some(binding.clone());
    m0.layers[1].scale = 0.0;
    let m1 = ::av_scene3d::material::Material::default();
    let data = ::av_scene3d::res_model::ModelData {
        meshes: vec![
            ::av_api::s3dlib::model_data::ModelMesh::default(),
            ::av_api::s3dlib::model_data::ModelMesh::default(),
        ],
        materials: vec![m0, m1],
    };
    let inst = ::av_scene3d::model::ModelInstance::with_data(data);
    ::av_scene3d::res_com::ModelInstanceCom::new(inst, Some(res_model())) as Rc<dyn ModelInstanceInterface>
}

// The instance hands out its material cell by raw pointer; the tests use one at a time.
#[allow(clippy::mut_from_ref)]
fn material(inst: &dyn ModelInstanceInterface, i: u32) -> &mut ::av_scene3d::material::Material {
    let mm = inst.as_mesh_and_material().expect("mesh and material");
    // SAFETY: material i of the live test instance; no other borrow is alive while it is used.
    unsafe { &mut *mm.material_mut(i) }
}

fn snapshot(inst: &Rc<dyn ModelInstanceInterface>) -> (i32, [u32; 5], Vec<::av_scene3d::material::Material>, u32) {
    let ms = vec![material(&**inst, 0).clone(), material(&**inst, 1).clone()];
    let scale_bits = material(&**inst, 0).layers[1].scale.to_bits();
    (inst.get_properties(), inst.get_draw_attributes(), ms, scale_bits)
}

/// An unchanged instance restores to itself without a material write: the live binding stays the same object and its reference count does not move.
/// Why: deep-cloning every material on each reuse was the restore's cost, and an unchanged material is already the pristine state.
#[test]
fn an_untouched_instance_restores_without_rewriting_its_materials() {
    let b = ::av_scene3d::texture_binding::TextureBindingRef::standalone(vec![1]);
    let inst = fresh(&b);
    let p = PortPristine::capture(&*inst).expect("pristine");
    let before = snapshot(&inst);
    let refs = b.ref_count();
    assert!(p.restore(&inst));
    assert_eq!(snapshot(&inst), before);
    assert_eq!(b.ref_count(), refs, "no clone/drop of the binding");
}

/// Behaviour: every change `AddModel`'s callers make (properties, draw attributes, a night layer,
/// a sign-only change of a layer scale) is undone: the restored instance equals a fresh one bit
/// for bit, and only the changed material was rewritten.
/// Why: B0444; a reused instance must be indistinguishable from `GetModelInstance`'s.
#[test]
fn a_changed_instance_restores_bit_identical_to_fresh() {
    let b = ::av_scene3d::texture_binding::TextureBindingRef::standalone(vec![1]);
    let night = ::av_scene3d::texture_binding::TextureBindingRef::standalone(vec![2]);
    let inst = fresh(&b);
    let p = PortPristine::capture(&*inst).expect("pristine");
    let pristine = snapshot(&inst);
    inst.set_properties(inst.get_properties() | 0x41);
    let mut a = inst.get_draw_attributes();
    a[0] |= 0x0305;
    inst.set_draw_attributes(&mut a);
    let m = material(&*inst, 0);
    m.layer_count = 2;
    m.layers[1].binding = Some(night.clone());
    m.layers[1].scale = -0.0;
    assert_ne!(snapshot(&inst), pristine);
    assert!(p.restore(&inst));
    assert_eq!(snapshot(&inst), pristine);
    assert_eq!(material(&*inst, 0).layers[1].scale.to_bits(), 0.0f32.to_bits(), "-0.0 is not 0.0");
    assert_eq!(night.ref_count(), 1, "the night layer's binding was released");
}

/// A [`ShadowEnv`] for `port_emit_shadow`: `FindModelTransform` puts the position in the
/// translation and counts its calls; `AddShadow` records the box and transform and returns -1.
struct Env {
    level: i32,
    key: Option<u32>,
    finds: Cell<u32>,
    shadows: RefCell<Vec<(BoundingBox, Transform)>>,
}

impl Env {
    fn new(level: i32, key: Option<u32>) -> Env {
        Env { level, key, finds: Cell::new(0), shadows: RefCell::default() }
    }
}

impl ShadowEnv for Env {
    fn model_instance_id(
        &self,
        _: &Rc<dyn OccupantInterface>,
        _: i32,
        _: i32,
        _: i32,
        _: bool,
        _: &mut u32,
        _: &mut u32,
    ) -> u32 {
        1
    }
    fn res_model(&self, _: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        None
    }
    fn view_scale(&self) -> f32 {
        1.0
    }
    fn render_level(&self) -> i32 {
        self.level
    }
    fn shadow_min_size(&self) -> f32 {
        0.0
    }
    fn find_model_transform(
        &self,
        _: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        _: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        self.finds.set(self.finds.get() + 1);
        let a = if use_rotation { rotation.to_f32_lossy() * 0.5 } else { 0.25 };
        out.rot.rows[0] = Vector3 { x: a.cos(), y: 0.0, z: a.sin() };
        out.rot.rows[2] = Vector3 { x: -a.sin(), y: 0.0, z: a.cos() };
        out.trans_scale[..3].copy_from_slice(pos);
        out.flags |= 5;
        out.generation = out.generation.wrapping_add(2);
    }
    fn transform_bounding_box(&self, t: &Transform, b: &mut BoundingBox) {
        crate::view_utilities::ViewUtilities::transform_bounding_box(t, b);
    }
    fn mesh_vertex_count(&self, _: *mut ModelMesh) -> u32 {
        0
    }
    fn extract_elements(&self, _: *mut ModelMesh, _: u32, _: &mut [Vector3], _: &mut [Vector2]) {}
    fn has_shadow_target(&self) -> bool {
        true
    }
    fn add_shadow(
        &self,
        _: Option<&TextureBindingRef>,
        _: i32,
        _: &[Vector3],
        _: &[Vector2],
        bbox: &BoundingBox,
        t: &Transform,
    ) -> i32 {
        self.shadows.borrow_mut().push((*bbox, t.clone()));
        -1
    }
    fn port_transform_memo_key(&self, _: &dyn PropertyHolderInterface, _: bool) -> Option<u32> {
        self.key
    }
}

fn source() -> PortShadowSource {
    let mesh = || PortShadowMesh {
        tex: None,
        n: 3,
        verts: vec![Vector3 { x: 0.0, y: 0.0, z: 0.0 }; 3],
        uvs: vec![Vector2 { x: 0.0, y: 0.0 }; 3],
    };
    PortShadowSource {
        bounds: BoundingBox { min: Vector3 { x: -1.0, y: 0.0, z: -2.0 }, max: Vector3 { x: 1.0, y: 3.0, z: 2.0 } },
        meshes: Rc::new(vec![mesh(), mesh()]),
    }
}

fn live_model_maker() -> ModelMaker {
    let mm = ModelMaker::new();
    mm.port_res_memo.set_enabled(true);
    mm.port_res_memo.set_persistent(true);
    mm
}

/// What the uncached path builds for `occ` (the operations of `CreateOccupantShadow`).
fn expected(
    env: &Env,
    occ: &dyn OccupantInterface,
    is_port_side: bool,
    rotation: i32,
    src: &PortShadowSource,
) -> (Transform, BoundingBox) {
    let holder = occ.as_property_holder().expect("holder");
    let mut pos = [0.0f32; 3];
    occ.get_position(&mut pos);
    let n = env.finds.get();
    let r = port_shadow_transform(env, &*holder, is_port_side, rotation, &pos, &src.bounds);
    env.finds.set(n);
    r
}

/// A stationary occupant's kept shadow replays with the transform built once: the second zoom back makes no `FindModelTransform` call and makes the same `AddShadow` calls (box at render level 5+ = the transformed model bounds, same transform) as the full rebuild. When the occupant moves, the transform is rebuilt for the new position.
/// Why: 40k shadow replays per zoom rebuilt identical transforms.
#[test]
fn a_kept_shadow_reuses_its_transform_until_the_occupant_moves() {
    let mm = live_model_maker();
    let fo = FakeOccupant::at_cell(0x2781_28a0, 3, 4);
    let occ = fo.occupant();
    let holder = occ.as_property_holder().expect("holder");
    let src = source();
    let sig: PortShadowSig = (2, 1, 3, false, 5, 0, 0, 1, 0, 0);
    mm.port_occupant_cache.borrow_mut().put_shadow(&occ, sig, Some(src.clone()));
    let env = Env::new(5, Some(0));
    let want = expected(&env, &*occ, false, 3, &src);
    for round in 1..=2 {
        assert_eq!(mm.port_emit_shadow(&env, &occ, &*holder, false, 3, (2, 1), &src), 1);
        assert_eq!(env.finds.get(), 1, "round {round}: built once");
    }
    let calls = env.shadows.take();
    assert_eq!(calls.len(), 4, "one AddShadow per mesh per round");
    for (bb, t) in &calls {
        assert_eq!((bb, t), (&want.1, &want.0));
    }
    fo.position.set([100.0, 2.0, 50.0]);
    let moved = expected(&env, &*occ, false, 3, &src);
    assert_ne!(moved.0, want.0);
    mm.port_emit_shadow(&env, &occ, &*holder, false, 3, (2, 1), &src);
    assert_eq!(env.finds.get(), 2, "moved: rebuilt");
    let calls = env.shadows.take();
    assert!(calls.iter().all(|(bb, t)| (bb, t) == (&moved.1, &moved.0)));
    // Another orientation or night flag than the memo's is a rebuild too.
    mm.port_emit_shadow(&env, &occ, &*holder, true, 3, (2, 1), &src);
    assert_eq!(env.finds.get(), 3);
}

/// Without a memo key (a ground-following model reads the terrain and networks) every replay rebuilds the transform; below render level 5 the box is the occupant's bounding box.
/// Why: `FindModelTransform` depends on state the key cannot see, so its result cannot be memoised; the occupant box is used at levels below 5.
#[test]
fn an_unkeyed_shadow_rebuilds_and_low_levels_use_the_occupant_box() {
    let mm = live_model_maker();
    let fo = FakeOccupant::at_cell(0x2781_28a0, 1, 1);
    let occ = fo.occupant();
    let holder = occ.as_property_holder().expect("holder");
    let src = source();
    mm.port_occupant_cache.borrow_mut().put_shadow(&occ, (2, 0, 0, false, 4, 0, 0, 1, 0, 0), Some(src.clone()));
    let env = Env::new(4, None);
    mm.port_emit_shadow(&env, &occ, &*holder, false, 0, (2, 0), &src);
    mm.port_emit_shadow(&env, &occ, &*holder, false, 0, (2, 0), &src);
    assert_eq!(env.finds.get(), 2);
    let (lo, hi) = fo.bbox.get();
    let ob =
        BoundingBox { min: Vector3 { x: lo[0], y: lo[1], z: lo[2] }, max: Vector3 { x: hi[0], y: hi[1], z: hi[2] } };
    let want = expected(&env, &*occ, false, 0, &src);
    assert!(env.shadows.take().iter().all(|(bb, t)| (bb, t) == (&ob, &want.0)));
}
