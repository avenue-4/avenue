//! Checks `RenderActiveParticles` (both paths) and `RenderActiveParticlesVB` against a recorded reference output. The tests replay the same cases with fakes that print the same lines.
use super::*;
use crate::particles_description::ParticlesDescriptionBase;
use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use std::cell::Cell;
use std::fmt::Write as _;

type Out = Rc<RefCell<String>>;

fn dw(o: &mut String, b: &[u8], n: usize) {
    for i in 0..n {
        write!(o, " {:08x}", u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())).unwrap();
    }
}

/// The draw context; `.1`/`.2` are the addresses of the fake meshes (24 B) and materials
/// (80 B) that the mesh path prints by index.
struct Dc(Out, Cell<usize>, Cell<usize>);
impl ParticlesDrawContext for Dc {
    fn f18(&self) -> i32 {
        unimplemented!()
    }
    fn camera_axes(&self) -> [f32; 6] {
        unimplemented!()
    }
    fn set_self_lit_shade(&self, _c: &Vector3) {}
    fn reset_model_view_transform(&self) {}
    fn set_render_state(&self, _s: &PackedRenderStateBits) {}
    fn reset_shade(&self) {}
    fn set_texture(&self, id: u32, stage: i32) {
        writeln!(self.0.borrow_mut(), "SetTexture {id} {stage}").unwrap();
    }
    fn draw_primitive_pool(&self, p: &mut PrimitivePool) -> u64 {
        let mut o = self.0.borrow_mut();
        let (vu, st, iu) = (p.vertices_used, p.stride as usize, p.indices_used);
        writeln!(o, "Draw vused={vu} iused={iu} fc={}", p.vertices_per_prim).unwrap();
        for k in 0..vu as usize {
            write!(o, " v{k}").unwrap();
            dw(&mut o, &p.vertices[k * st..], st / 4);
            o.push('\n');
        }
        o.push_str(" idx");
        for k in 0..iu as usize {
            write!(o, " {}", p.indices[k]).unwrap();
        }
        o.push('\n');
        0
    }
    fn set_model_transform(&self, t: &Transform) {
        let mut o = self.0.borrow_mut();
        write!(o, "SetModelTransform {} {}", t.generation, t.flags).unwrap();
        for r in &t.rot.rows {
            for v in [r.x, r.y, r.z] {
                write!(o, " {:08x}", v.to_bits()).unwrap();
            }
        }
        for v in t.trans_scale {
            write!(o, " {:08x}", v.to_bits()).unwrap();
        }
        o.push('\n');
    }
    fn set_render_state_material(&self, m: &Material, a: &mut GSDrawAttributes) {
        let k = (std::ptr::from_ref::<Material>(m) as usize - self.2.get()) / std::mem::size_of::<Material>();
        let mut o = self.0.borrow_mut();
        write!(o, "SetRenderState m{k} {:04x}", a.flags).unwrap();
        for v in a.color {
            write!(o, " {:08x}", v.to_bits()).unwrap();
        }
        o.push('\n');
    }
    fn render_mesh(&self, m: &ModelMesh) {
        let k = (std::ptr::from_ref::<ModelMesh>(m) as usize - self.1.get()) / 24;
        writeln!(self.0.borrow_mut(), "RenderMesh {k}").unwrap();
    }
    fn model_view(&self) -> crate::model_based_particles_effect::FakePerspectiveView {
        unreachable!()
    }
    fn draw_context(&self) -> &::av_scene3d::draw_context::DrawContext {
        unreachable!()
    }
}

/// Two meshes and two materials, by address (slots 3, 5, 7).
struct MM {
    n: Cell<i32>,
    meshes: Box<[ModelMesh; 2]>,
    mats: Box<[Material; 2]>,
}
impl Object for MM {}
impl MeshAndMaterialInterface for MM {
    fn mesh_count(&self) -> i32 {
        self.n.get()
    }
    fn mesh(&self, i: u32) -> *const ModelMesh {
        &raw const self.meshes[i as usize]
    }
    fn mesh_mut(&self, i: u32) -> *mut ModelMesh {
        (&raw const self.meshes[i as usize]).cast_mut()
    }
    fn material(&self, i: u32) -> *const Material {
        &raw const self.mats[i as usize]
    }
    fn material_mut(&self, i: u32) -> *mut Material {
        (&raw const self.mats[i as usize]).cast_mut()
    }
}

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

fn desc_full() -> ParticlesDescriptionBase {
    let mut b = ParticlesDescriptionBase::new();
    b.vectors_b0 = vec![v3(0.25, 0.5, 1.0), v3(1.0, 0.0, 0.125), v3(0.5, 0.75, 0.3)];
    b.floats_c8 = vec![1.0, 0.5, 0.0];
    b.floats_e0 = vec![50.0, 100.0, 25.0];
    b.floats_110 = vec![0.0, 0.25, 0.125];
    b
}

fn new_effect(b: &ParticlesDescriptionBase) -> Rc<GeometrySourcedParticlesEffect> {
    let e = GeometrySourcedParticlesEffect::new();
    let d = FxParticlesDescription { base: b.clone(), ref_count: Cell::new(1) };
    *e.base.description.borrow_mut() = Some(Rc::new(d));
    e.gs.borrow_mut().particles_created = 1;
    let mut st = e.base.st.borrow_mut();
    st.emitter_center = [1.5, -2.0, 3.0];
    st.color = [1.0, 0.5, 0.75];
    st.emitter_box = [0.0; 6]; // the driver's `this` is calloc'd (no constructor)
    drop(st);
    e
}
/// An effect on the mesh path (`mesh_effect` clears the flag, a mesh-and-material of `n` meshes),
/// the context pointed at its fake meshes and materials and `ctx_flags` = 4.
fn mesh_effect(n: i32, dc: &Dc) -> (Rc<GeometrySourcedParticlesEffect>, Rc<MM>) {
    let e = new_effect(&desc_full());
    e.gs.borrow_mut().particles_created = 0;
    let null = || ModelMesh {
        vertices: std::ptr::null_mut(),
        indices: std::ptr::null_mut(),
        primitives: std::ptr::null_mut(),
    };
    let mm = Rc::new(MM { n: Cell::new(n), meshes: Box::new([null(), null()]), mats: Box::default() });
    dc.1.set(mm.meshes.as_ptr() as usize);
    dc.2.set(mm.mats.as_ptr() as usize);
    let mmd: Rc<dyn MeshAndMaterialInterface> = mm.clone();
    *e.mesh.borrow_mut() = Some(mmd);
    e.base.sim.particle_count.set(4);
    (e, mm)
}

fn dc_out() -> (Out, Dc) {
    let o: Out = Rc::new(RefCell::new(String::new()));
    let dc = Dc(o.clone(), Cell::new(0), Cell::new(0));
    (o, dc)
}

/// Through virtual slot 21: sets the model transform, then for each mesh calls `SetRenderState(Material(i), {0, 1, 1, 1, 1})` and `RenderMesh(Mesh(i))` in order, and zeroes the counter field.
#[test]
fn mesh_path_draws_every_mesh_with_its_material_through_slot_21() {
    let (o, dc) = dc_out();
    let (e, _mm) = mesh_effect(2, &dc);
    ParticlesEffectVirtuals::render_active_particles(&*e, &dc);
    let out = o.borrow().clone();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    assert!(lines[0].starts_with("SetModelTransform 0 "), "{out}");
    let one = " 3f800000 3f800000 3f800000 3f800000";
    assert_eq!(lines[1], format!("SetRenderState m0 0000{one}"));
    assert_eq!(lines[2], "RenderMesh 0");
    assert_eq!(lines[3], format!("SetRenderState m1 0000{one}"));
    assert_eq!(lines[4], "RenderMesh 1");
    assert_eq!(e.base.sim.particle_count.get(), 0);
    // Nothing of the effect is left borrowed after the draw.
    assert!(e.gs.try_borrow_mut().is_ok() && e.base.st.try_borrow_mut().is_ok());
    assert!(e.mesh.try_borrow_mut().is_ok() && e.pools.try_borrow_mut().is_ok());
}

/// `MeshCount()` == 0 skips the loop. The transform is still set and the counter is zeroed.
#[test]
fn mesh_path_without_meshes_only_sets_the_transform() {
    let (o, dc) = dc_out();
    let (e, _mm) = mesh_effect(0, &dc);
    e.render_active_particles_impl(&dc);
    let out = o.borrow().clone();
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("SetModelTransform 0 "));
    assert_eq!(e.base.sim.particle_count.get(), 0);
}

/// The model transform is the source transform with its counter cleared, multiplied by the effect transform.
#[test]
fn mesh_path_model_transform_is_source_times_effect() {
    let (o, dc) = dc_out();
    let (e, _mm) = mesh_effect(0, &dc);
    {
        let mut st = e.base.st.borrow_mut();
        st.xf_source.generation = 7;
        st.xf_source.trans_scale = [1.0, 2.0, 3.0, 1.0];
        st.xf_effect.trans_scale = [10.0, 20.0, 30.0, 1.0];
    }
    let mut want = e.base.st.borrow().xf_source.clone();
    want.generation = 0;
    let xe = e.base.st.borrow().xf_effect.clone();
    want.mul_assign(&xe);
    e.render_active_particles_impl(&dc);
    let mut line = format!("SetModelTransform {} {}", want.generation, want.flags);
    for r in &want.rot.rows {
        for v in [r.x, r.y, r.z] {
            write!(line, " {:08x}", v.to_bits()).unwrap();
        }
    }
    for v in want.trans_scale {
        write!(line, " {:08x}", v.to_bits()).unwrap();
    }
    assert_eq!(o.borrow().lines().next(), Some(line.as_str()));
    // The effect's own transforms are untouched.
    assert_eq!(e.base.st.borrow().xf_source.generation, 7);
}

/// With the particle flag set, or without a mesh, the particle path runs: no mesh calls, the counter is kept, and the box is reset to the centre.
#[test]
fn particle_path_when_particles_exist_or_no_mesh() {
    let (o, dc) = dc_out();
    let (e, _mm) = mesh_effect(2, &dc);
    e.gs.borrow_mut().particles_created = 1;
    e.render_active_particles_impl(&dc);
    assert_eq!(o.borrow().as_str(), "");
    assert_eq!(e.base.sim.particle_count.get(), 4);
    assert_eq!(e.base.st.borrow().emitter_box, [1.5, -2.0, 3.0, 1.5, -2.0, 3.0]);

    let (o, dc) = dc_out();
    let (e, _mm) = mesh_effect(2, &dc);
    *e.mesh.borrow_mut() = None;
    e.render_active_particles_impl(&dc);
    assert_eq!(o.borrow().as_str(), "");
    assert_eq!(e.base.sim.particle_count.get(), 4);
}

/// Both vertex-buffer particle paths ask the driver for the vertex-buffer extension by the ID the
/// original driver answers, 0x09cd86f9. The old code asked for the typo 0x09cd8df9, which no
/// driver answers, so the extension was never found.
#[test]
fn render_active_particles_vb_queries_original_extension_iid() {
    use crate::particles_effect::ParticlesVertexBufferExtension;
    use framework::object::RoleLookup as _;

    struct Ext;
    impl Object for Ext {
        framework::interfaces! { Ext { dyn DriverVertexBufferExtension, dyn ParticlesVertexBufferExtension } }
    }
    impl DriverVertexBufferExtension for Ext {
        fn max_vertices(&self, _: u32) -> u32 {
            4
        }
        fn get_vertices(&self, _: u32, _: u32) -> *mut u8 {
            std::ptr::null_mut()
        }
        fn release_vertices(&self, _: u32) {}
        fn draw_prims_indexed(&self, _: u32, _: i32, _: u32, _: &[u16], _: *mut u8, _: u32) {}
    }
    impl ParticlesVertexBufferExtension for Ext {
        fn max_vertices(&self, _: u32) -> u32 {
            8
        }
        fn get_vertices(&self, _: u32, _: u32) -> bool {
            false
        }
        fn release_vertices(&self, _: u32, _: &[u8]) {}
        fn draw_indexed(&self, _: u32, _: u32, _: u32, _: &[u16], _: &[u8], _: u32) {}
    }

    /// A driver that hands out the extension for one ID only, and logs the IDs it is asked.
    struct Driver {
        answers: u32,
        asked: RefCell<Vec<u32>>,
    }
    impl Object for Driver {
        fn by_id(self: Rc<Self>, iid: u32) -> Option<framework::DynObj> {
            self.asked.borrow_mut().push(iid);
            (iid == self.answers).then(|| Rc::new(Ext) as framework::DynObj)
        }
    }

    let real = Rc::new(Driver { answers: 0x09cd_86f9, asked: RefCell::default() });
    let mesh_ext = real.role::<dyn DriverVertexBufferExtension>().expect("geometry-sourced particles");
    assert_eq!(mesh_ext.max_vertices(0), 4);
    let ext = real.role::<dyn ParticlesVertexBufferExtension>().expect("plain particles");
    assert_eq!(ext.max_vertices(0), 8);
    assert_eq!(*real.asked.borrow(), [0x09cd_86f9, 0x09cd_86f9]);

    let typo = Rc::new(Driver { answers: 0x09cd_8df9, asked: RefCell::default() });
    assert!(typo.role::<dyn DriverVertexBufferExtension>().is_none());
    assert!(typo.role::<dyn ParticlesVertexBufferExtension>().is_none());
}

/// `SetRenderState` reads the draw attributes as a flags word followed by four floats, taken by their raw bits.
#[test]
fn draw_attributes_words() {
    let a = GSDrawAttributes { flags: 0x0a08, color: [1.0, 0.5, -2.0, 0.25] };
    assert_eq!(a.words(), [0x0a08, 0x3f80_0000, 0x3f00_0000, 0xc000_0000, 0x3e80_0000]);
    let z = GSDrawAttributes { flags: 0, color: [1.0; 4] };
    assert_eq!(z.words(), [0, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000]);
}
