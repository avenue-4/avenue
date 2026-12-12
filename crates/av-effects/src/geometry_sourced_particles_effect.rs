//! Geometry-sourced particle effect: it explodes a model. Each diced quad or triangle of the model's meshes becomes one particle, pushed away from an explosion point.
//! It extends the base particle effect [`ParticlesEffect`], overriding its virtual methods [`ParticlesEffectVirtuals`] and passing itself to the base as `this`. Floats are `f32`, and random draws come from the base's random generator ([`PARTICLES_EFFECT_RANDOM`]) in a fixed order.
//! The `av_iface::ModelMesh` pointers follow `av_scene3d::model_processor`: `f0`, `f8` and `f10` are `Arc::into_raw` of the av_scene3d `VertexArray`, `IndexArray` and `PrimitiveArray` (null means none), and `Material(i)` is the av_scene3d `Material`.

use framework::collections::HashMap;
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;

use ::av_lib::primitive_pool::PrimitivePool;
use ::av_scene3d::material::Material as ResMaterial;
use ::av_scene3d::res_model::{IndexArray, ModelMesh as ResMesh, PrimitiveArray, VertexArray};
use ::av_scene3d::texture_binding::TextureBindingRef;
use ::av_scene3d::triangle_iterator::TriangleIterator;
use av_iface::types::{BoundingBox, Vector2, Vector3};
use av_iface::*;
use graphic::simgl_help::vertex_format::extract_elements;

use crate::particle_system::simulator_add_particle;
use crate::particles_description::FxParticlesDescription;
use crate::particles_effect::{
    EffectsParticle, PARTICLES_EFFECT_RANDOM, ParticlesDrawContext, ParticlesEffect, ParticlesEffectVirtuals,
};

/// Allocation size of one particle: 0x48 bytes. A particle is the base's 0x44-byte particle plus the quad/triangle index at offset 0x44.
/// The static word behind it is never initialised.
pub const GS_PARTICLE_ALLOCATOR_SIZE: u32 = 0x48;
/// Type and group of the 3D model resource whose id is passed to the geometry-source setter: the qword `0xbadb57f1_5ad0e817` at the key's start.
pub const SCENE_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const SCENE_MODEL_GROUP: u32 = 0xbadb_57f1;

/// Record for one diced quad or triangle (0x3c bytes), stored in the effect's quad-tri list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuadTri {
    /// Nine floats (the negated half offset and the two edge steps through the effect rotation and
    /// scale; see `DiceAndAddQuad` / `AddTriangle`).
    pub f: [f32; 9],
    /// Three texture coordinates.
    pub uv: [Vector2; 3],
}

/// The fields of GeometrySourcedParticlesEffect after its base, by offset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeometrySourcedState {
    /// A list of `QuadTri`.
    pub quad_tris: Vec<QuadTri>,
    /// 1 = quads (set by the constructor), 0 = triangles (set by `set_description_impl`).
    pub use_quads: u8,
    /// A list of `u32` values, the first texture id of each binding.
    pub texture_ids: Vec<u32>,
    /// Whether the particles were created, set by `generate_new_particles_impl`.
    pub particles_created: u8,
    /// The point the explosion comes from.
    pub explosion_point: [f32; 3],
    /// 10.0 from the constructor, `f148^2 * 1024` from `set_description_impl`.
    pub explosion_scale: f32,
    /// The front of the explosion (advanced in `update_particle_physics_impl`), its value at the
    /// last `generate_new_particles_impl`, and the force of the curve.
    pub explosion_front: f32,
    pub front_at_last_spawn: f32,
    pub curve_force: f32,
    /// The offset along the view direction (set by `set_float_params_impl` for parameter type 257).
    pub view_offset: f32,
}

/// `GeometrySourcedParticlesEffect` (sizeof 0x318).
pub struct GeometrySourcedParticlesEffect {
    /// The base particle effect, `ParticlesEffect`.
    pub base: ParticlesEffect,
    /// Plain data (`GeometrySourcedState`).
    pub gs: RefCell<GeometrySourcedState>,
    /// A list of `PrimitivePool`, one per texture.
    pub pools: RefCell<Vec<PrimitivePool>>,
    /// A list of `TextureBindingRef` references (null entries allowed).
    pub textures: RefCell<Vec<Option<TextureBindingRef>>>,
    /// The geometry source, a mesh and material (`MeshAndMaterialInterface`).
    pub mesh: RefCell<Option<Rc<dyn MeshAndMaterialInterface>>>,
    /// The quad-tri index of each particle, by particle address. Unlike the original game, the
    /// base's `EffectsParticle` ends before these 4 bytes, so this table stands in for them
    /// until the record gets the field.
    pub particle_f44: RefCell<HashMap<usize, u32>>,
}

use framework::cast::*;
use framework::x86::cvttss2si64;

/// A float field of the particle at `off`; the fields in that range are all stored in `f1c`.
fn pget(p: &EffectsParticle, off: usize) -> f32 {
    f32::from_bits(p.tail_words[(off - 0x1c) / 4])
}

fn pset(p: &mut EffectsParticle, off: usize, v: f32) {
    p.tail_words[(off - 0x1c) / 4] = v.to_bits();
}

/// The av_scene3d array behind one pointer of a `av_iface::ModelMesh` (from `Arc::into_raw`).
///
/// # Safety
/// `p` is null or a live `Arc::into_raw::<T>` pointer.
unsafe fn arc_of<T>(p: *mut c_void) -> Option<Arc<T>> {
    if p.is_null() {
        return None;
    }
    let p = p as *const T;
    // SAFETY: `p` is non-null here and is the `Arc::into_raw` of a `T` (the av_iface convention) that the mesh keeps alive.
    unsafe { Arc::increment_strong_count(p) };
    // SAFETY: the count was raised on the line above, so the new Arc owns its own count.
    Some(unsafe { Arc::from_raw(p) })
}

/// The vertex array of a mesh (the original dereferences it unchecked).
fn vertex_array(m: &ModelMesh) -> &VertexArray {
    assert!(!m.vertices.is_null(), "cS3DMesh without vertex array (+0x00)");
    // SAFETY: `f0` is non-null (asserted) and is the `Arc::into_raw` of the vertex array, kept alive by the mesh that the borrow comes from.
    unsafe { &*(m.vertices as *const VertexArray) }
}

/// The number of primitives of a mesh: `(end - begin) / 12` of the primitive array.
fn prim_count(m: &ModelMesh) -> u32 {
    assert!(!m.primitives.is_null(), "cS3DMesh without primitive array (+0x10)");
    // SAFETY: `f10` is non-null (asserted) and is the `Arc::into_raw` of the primitive array, kept alive by the mesh.
    (unsafe { &*(m.primitives as *const PrimitiveArray) }.prims.len()).trunc::<u32>()
}

/// `MeshAndMaterialInterface::Material(i)` (slot 7, `call *0x38(%rax)`): the interior pointer to the
/// mesh's Material.
fn material_of(mm: &dyn MeshAndMaterialInterface, i: u32) -> &ResMaterial {
    let p = mm.material_mut(i);
    assert!(!p.is_null(), "cIS3DMeshAndMaterial::Material null (the original dereferences it)");
    // SAFETY: the record lives in the mesh-and-material, which outlives the borrow of `mm`.
    unsafe { &*p }
}

/// `MeshAndMaterialInterface::Mesh(i)` (slot 5, `call *0x28(%rax)`).
fn mesh_of(mm: &dyn MeshAndMaterialInterface, i: u32) -> &ModelMesh {
    // SAFETY: `Mesh(i)` is an interior pointer of the mesh-and-material, which outlives the borrow of `mm`.
    unsafe { &*mm.mesh_mut(i) }
}

/// Reads `n` vertex positions from the vertex array into a vector of `Vector3`.
fn extract_positions(va: &VertexArray, n: u32) -> Vec<Vector3> {
    let mut b = vec![0u8; n as usize * 12];
    extract_elements(n, &va.data, &mut b, va.format, 0, 0);
    let f = |k: usize| f32::from_le_bytes(b[k..k + 4].try_into().unwrap());
    (0..n as usize).map(|i| Vector3 { x: f(i * 12), y: f(i * 12 + 4), z: f(i * 12 + 8) }).collect()
}

/// Reads `n` texture coordinates from the vertex array into a vector of `Vector2`.
fn extract_uvs(va: &VertexArray, n: u32) -> Vec<Vector2> {
    let mut b = vec![0u8; n as usize * 8];
    extract_elements(n, &va.data, &mut b, va.format, 7, 0);
    let f = |k: usize| f32::from_le_bytes(b[k..k + 4].try_into().unwrap());
    (0..n as usize).map(|i| Vector2 { x: f(i * 8), y: f(i * 8 + 4) }).collect()
}

fn _index_array_type(_: &IndexArray) {}

impl GeometrySourcedParticlesEffect {
    /// Builds an effect with the base initialised, an empty quad-tri list, the mode set to quads, the explosion point at zero, and the pool, id, texture and mesh fields zeroed. The `explosion_scale` field starts at 10.0 and `view_offset`
    /// at 0.
    /// The fields `explosion_front`, `front_at_last_spawn` and `curve_force` start at zero here.
    /// Use [`Self::new`] to get the object registered for the virtual calls.
    pub fn new_plain() -> Self {
        Self {
            base: ParticlesEffect::new(),
            gs: RefCell::new(GeometrySourcedState { use_quads: 1, explosion_scale: 10.0, ..Default::default() }),
            pools: RefCell::new(Vec::new()),
            textures: RefCell::new(Vec::new()),
            mesh: RefCell::new(None),
            particle_f44: RefCell::new(HashMap::default()),
        }
    }

    /// Constructs the effect as a shared handle. The object passes itself to the base's methods as `this`, so their virtual calls reach its overrides.
    pub fn new() -> Rc<Self> {
        Rc::new(Self::new_plain())
    }

    /// The quad-tri index of a particle this effect created.
    pub fn particle_quad_index(&self, p: &EffectsParticle) -> Option<u32> {
        self.particle_f44.borrow().get(&(std::ptr::from_ref::<EffectsParticle>(p) as usize)).copied()
    }

    /// Initialises the effect. Returns true straight away if it is already initialised, otherwise runs the base initialisation.
    pub fn init_impl(&self) -> bool {
        if self.base.sim.initialized.get() {
            return true;
        }
        self.base.init_impl()
    }

    /// Shuts the effect down when it is initialised: clears and releases the mesh, then runs the base shutdown.
    pub fn shutdown_impl(&self) {
        if !self.base.sim.initialized.get() {
            return;
        }
        let old = self.mesh.borrow_mut().take();
        drop(old);
        self.base.shutdown_impl(self);
    }

    /// Rebuilds the texture-id list from the first texture id of each binding (0 for an empty binding).
    /// Resizes the pool list to one pool per binding, creating new pools and dropping extra ones.
    /// Then sets each pool's format: the quad layout with the quad-tri index initialiser when quads, or the three-component layout without one for triangles.
    pub fn setup_arrays(&self) {
        let quads = {
            let mut gs = self.gs.borrow_mut();
            gs.texture_ids.clear();
            for t in self.textures.borrow().iter() {
                gs.texture_ids.push(t.as_ref().map_or(0, |b| b.texture(0)));
            }
            gs.use_quads != 0
        };
        let n = self.gs.borrow().texture_ids.len();
        let mut pools = self.pools.borrow_mut();
        pools.truncate(n);
        while pools.len() < n {
            pools.push(PrimitivePool::new());
        }
        for p in pools.iter_mut() {
            if quads {
                p.set_format(0, 4, 6, 10, None, Some(PrimitivePool::quad_tri_list_index_init));
            } else {
                p.set_format(0, 3, 0, 10, None, None);
            }
        }
    }

    /// Sets the geometry source from a mesh. A different mesh is stored, taking a reference to the new one before releasing the old. The texture list is cleared from the back.
    /// With a mesh, for each material that has layers, the layer-0 binding is added to the texture list, taking a reference. Then the arrays are rebuilt.
    pub fn set_geometry_source(&self, mm: Option<&Rc<dyn MeshAndMaterialInterface>>) {
        let same = match (&*self.mesh.borrow(), mm) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.mesh.replace(mm.cloned());
            drop(old);
        }
        {
            let mut t = self.textures.borrow_mut();
            while let Some(b) = t.pop() {
                drop(b);
            }
        }
        let cur = self.mesh.borrow().clone();
        if let Some(m) = cur {
            let n = m.mesh_count();
            let mut i = 0i32;
            while n != i {
                let mat = material_of(&*m, i.cast_unsigned());
                if mat.layer_count != 0 {
                    let b = mat.layers[0].binding.clone();
                    self.textures.borrow_mut().push(b);
                }
                i += 1;
            }
        }
        self.setup_arrays();
    }

    /// Sets the geometry source from a model resource id. Zero does nothing.
    /// Otherwise it fetches the 3D model resource with that id. If it loads, the current mesh is cleared and released, the new mesh-and-material is fetched into it, and it becomes the geometry source (rebuilding the textures). The resource is then released.
    /// Returns nothing.
    pub fn set_geometry_source_id(&self, id: u32) {
        if id == 0 {
            return;
        }
        let key = PersistResourceKey { type_id: SCENE_MODEL_TYPE, group_id: SCENE_MODEL_GROUP, instance_id: id };
        let rm = av_api::prelude::ctx().try_rm().expect("SL::spRM");
        let res = av_api::sl::rm_get::<dyn ResModelInterface>(&*rm, &key);
        if let Some(r) = res {
            let old = self.mesh.borrow_mut().take();
            drop(old);
            let mut slot = None;
            r.get_mesh_and_material(0, &mut slot);
            *self.mesh.borrow_mut() = slot;
            let m = self.mesh.borrow().clone();
            self.set_geometry_source(m.as_ref());
        }
    }

    /// Creates a particle at `pos`: allocates it, zeroes the `f1c` fields in two ranges, marks it alive at age 0 and sets its position.
    /// Random draws then follow in order: the velocity per axis, scaled to the description's speed when non-zero, plus a push away from the explosion point when `f148` > 0 (skipped if closer than 0.0001 squared); the life; then the values after the life, each drawn from its description range (1.0 with no draw when the range is zero).
    /// One more field and the quad-tri index are zeroed here; callers write the quad-tri index.
    pub fn create_particle_at(&self, pos: &Vector3) -> Box<EffectsParticle> {
        let mut p = Box::new(EffectsParticle::default());
        p.tail_words[0] = 0;
        p.tail_words[1] = 0;
        p.tail_words[2] = 0;
        p.tail_words[7] = 0;
        p.tail_words[8] = 0;
        p.tail_words[9] = 0;
        p.base.alive = 1;
        p.base.words_4[0] = 0;
        p.base.position_c = *pos;
        let d = self.base.desc();
        let db = &d.base;
        let f220 = self.base.st.borrow().float_params_21c[1];
        let mut rng = PARTICLES_EFFECT_RANDOM.lock().unwrap();
        let v6 = rng.random_double_range_uniform(f64::from(db.float_3c), f64::from(db.float_48)).to_f32_lossy();
        let v8 = rng.random_double_range_uniform(f64::from(db.float_40), f64::from(db.float_4c)).to_f32_lossy();
        let v10 = rng.random_double_range_uniform(f64::from(db.float_44), f64::from(db.float_50)).to_f32_lossy();
        pset(&mut p, 0x1c, v6);
        pset(&mut p, 0x20, v8);
        pset(&mut p, 0x24, v10);
        let v12 = rng.random_double_range_uniform(f64::from(db.float_54), f64::from(db.float_58));
        let v13 = v6;
        let v14 = v13 * v13;
        let mut v16 = v10;
        let v17 = v16 * v16;
        let mut v18 = v8;
        let v19 = v17 + (v14 + v18 * v18);
        if v19 > 0.0 {
            let v20 = (v12.to_f32_lossy()) / v19.sqrt();
            pset(&mut p, 0x1c, v13 * v20);
            v18 = v8 * v20;
            pset(&mut p, 0x20, v18);
            v16 = v10 * v20;
            pset(&mut p, 0x24, v16);
        }
        let v21 = pget(&p, 0x1c);
        let v23 = db.float_148;
        if v23 > 0.0 {
            let v24 = p.base.position_c.x - db.float_14c;
            let v27 = p.base.position_c.z - db.float_154;
            let v28 = p.base.position_c.y - db.float_150;
            let v29 = v24 * v24;
            let v30 = v27 * v27;
            let v31 = v30 + (v29 + v28 * v28);
            if !(v31 < 0.0001f32) {
                let v32 = v23 / v31.sqrt();
                let v33 = v21 + v24 * v32;
                let v34 = v28 * v32 + v18;
                let v35 = v27 * v32 + v16;
                pset(&mut p, 0x1c, v33);
                pset(&mut p, 0x20, v34);
                pset(&mut p, 0x24, v35);
            }
        }
        let v36 = rng.random_double_range_uniform(f64::from(db.float_18), f64::from(db.float_1c));
        p.base.words_4[1] = (v36.to_f32_lossy()).to_bits();
        let v37 = db.float_74;
        let v38 = rng.random_double_range_uniform(f64::from(1.0f32 - v37), f64::from(v37 + 1.0f32));
        pset(&mut p, 0x28, (v38.to_f32_lossy()) * f220);
        let v39 = db.float_78;
        let v40 = rng.random_double_range_uniform(f64::from(1.0f32 - v39), f64::from(v39 + 1.0f32));
        pset(&mut p, 0x2c, v40.to_f32_lossy());
        let v41 = db.float_7c;
        let v44 = if v41 == 0.0 {
            1.0f32
        } else {
            rng.random_double_range_uniform(f64::from(-v41), f64::from(v41)).to_f32_lossy()
        };
        pset(&mut p, 0x30, v44);
        p
    }

    /// Adds the particle to the simulator, after the mesh index byte (low byte of `f18`) and the
    /// quad-tri index of the geometry-sourced particle are set.
    fn add_gs_particle(&self, mut p: Box<EffectsParticle>, mesh: u32, quad: u32) {
        p.base.word_18 = (p.base.word_18 & !0xff) | (mesh & 0xff);
        self.particle_f44.borrow_mut().insert(&raw const *p as usize, quad);
        simulator_add_particle(&self.base.sim, p);
    }

    /// Cuts the quad (positions `v[0..4]`, uvs `uv[0..4]`) into an `n x n` grid, with cell size `1.0 / n` as `f32`.
    /// For each cell it creates a quad-tri record (half-cell edges turned and scaled by the effect rotation and scale, plus the cell's three texture corners) and a particle at the cell centre, offset by the effect translation, tagged with the mesh index and the quad-tri index.
    pub fn dice_and_add_quad(&self, positions: &[Vector3], uvs: &[Vector2], cells: u32, mesh_index: u32) {
        let (r, s, t) = {
            let st = self.base.st.borrow();
            (
                st.xf_effect.rot.rows,
                st.xf_effect.trans_scale[3],
                [st.xf_effect.trans_scale[0], st.xf_effect.trans_scale[1], st.xf_effect.trans_scale[2]],
            )
        };
        let (v6, v7, v8, v9) = (r[1].x, r[1].y, r[1].z, r[2].x);
        let v10 = (1.0f64 / f64::from(cells)).to_f32_lossy();
        let v11 = positions[1].x - positions[2].x;
        let v12 = positions[1].y - positions[2].y;
        let v13 = positions[1].z - positions[2].z;
        let v14 = v11 * v10;
        let v15 = v12 * v10;
        let v16 = v13 * v10;
        let v17 = positions[0].x;
        let v18 = positions[0].y;
        let v19 = v17 - positions[2].x;
        let v20 = v18 - positions[2].y;
        let v21 = positions[0].z - positions[2].z;
        let v22 = v19 * v10;
        let v23 = v20 * v10;
        let v24 = v21 * v10;
        let v25 = v22 * 0.5f32;
        let v26 = v23 * 0.5f32;
        let v27 = v24 * 0.5f32;
        let v28 = v6 * v14 + v7 * v15 + v8 * v16;
        let v29 = v9 * v14;
        let v30 = r[2].y;
        let v31 = v30 * v15 + v29;
        let v32 = r[2].z;
        let v33 = v32 * v16 + v31;
        let v34 = (positions[3].x - positions[2].x) * v10;
        let v35 = r[0].x;
        let v36 = v34 * v35;
        let v37 = v34 * v6;
        let v38 = v34 * v9;
        let v39 = v14 * v35;
        let v40 = (positions[3].y - positions[2].y) * v10;
        let v41 = r[0].y;
        let v42 = v40 * v7;
        let v43 = v40 * v30;
        let v44 = v15 * v41;
        let v45 = v40 * v41 + v36;
        let v46 = v42 + v37;
        let v47 = v43 + v38;
        let v48 = v44 + v39;
        let v49 = (positions[3].z - positions[2].z) * v10;
        let v50 = r[0].z;
        let v51 = v49 * v8;
        let v52 = v49 * v32;
        let v53 = v16 * v50;
        let v54 = v49 * v50 + v45;
        let v55 = v51 + v46;
        let v56 = v52 + v47;
        let v57 = v53 + v48;
        let v58 = v35 * v25 + v41 * v26 + v50 * v27;
        let v59 = v6 * v25 + v7 * v26 + v8 * v27;
        let v60 = v25 * v9;
        let v61 = v26 * v30 + v60 + v27 * v32;
        let v62 = v35 * positions[2].x + v41 * positions[2].y + v50 * positions[2].z;
        let v63 = v6 * positions[2].x + v7 * positions[2].y + v8 * positions[2].z;
        let v64 = v28 * s;
        let v65 = v33 * s;
        let v66 = v58 * s;
        let v67 = v59 * s;
        let v68 = v61 * s;
        let v69 = v9 * positions[2].x + v30 * positions[2].y + v32 * positions[2].z;
        let v70 = v62 * s;
        let v71 = v63 * s;
        let v72 = v69 * s;
        let v73 = s * v54;
        let v74 = s * v55;
        let v75 = s * v56;
        let v76 = s * v57;
        let v77 = v70 + t[0];
        let v78 = v71 + t[1];
        let v79 = v72 + t[2];
        let v88 = uvs[3].x - uvs[2].x;
        let v89 = uvs[1].y - uvs[2].y;
        let v90 = uvs[3].y - uvs[2].y;
        let v91 = v10 * (uvs[1].x - uvs[2].x);
        let v92 = v10 * v88;
        let v93 = v10 * v89;
        let v94 = v10 * v90;
        let mut v95 = self.gs.borrow().quad_tris.len().trunc::<u32>();
        let (v96, v97, v98) = (-v66, -v67, -v68);
        let mut v99 = 0u32;
        while v99 != cells {
            let v100 = v99.to_f32_lossy();
            let mut v101 = v93 * v100 + uvs[2].y;
            let mut v102 = v91 * v100 + uvs[2].x;
            let mut v103 = v65 * v100 + v79;
            let mut v104 = v64 * v100 + v78;
            let mut v105 = v100 * v76 + v77;
            let mut v106 = v102;
            let mut v107 = v95;
            let mut v108 = 0u32;
            loop {
                let v109 = v106 + v92;
                let v110 = v106 + v92;
                let v111 = v101 + v94;
                let v112 = v102 + v91;
                let v113 = v101 + v93;
                let q = QuadTri {
                    f: [v96, v97, v98, v73, v74, v75, v76, v64, v65],
                    uv: [Vector2 { x: v102, y: v101 }, Vector2 { x: v110, y: v111 }, Vector2 { x: v112, y: v113 }],
                };
                self.gs.borrow_mut().quad_tris.push(q);
                let pos = Vector3 { x: v66 + v105, y: v67 + v104, z: v68 + v103 };
                let p = self.create_particle_at(&pos);
                self.add_gs_particle(p, mesh_index, v107);
                v105 += v73;
                v104 += v74;
                v103 += v75;
                v107 = v107.wrapping_add(1);
                v108 += 1;
                if v108 == cells {
                    break;
                }
                v102 = v110;
                v106 = v109;
                v101 = v111;
            }
            v95 = v95.wrapping_add(cells);
            v99 += 1;
        }
    }

    /// Rebuilds the quad list from the model. Empties the quad-tri list.
    /// For each mesh whose material has layers, and each primitive whose vertex count is a multiple of 4, extracts positions and uvs and dices every 4 vertices with `n = (long)(sqrtf(the scale value * params.f0) *
    /// desc.f278)`.
    pub fn create_particles_from_model_quads(&self) {
        self.gs.borrow_mut().quad_tris.clear();
        let mm = self.mesh.borrow().clone().expect("CreateParticlesFromModelQuads: no mesh (+0x2e8)");
        let n = mm.mesh_count().cast_unsigned();
        let mut v5 = 0u32;
        while v5 < n {
            if material_of(&*mm, v5).layer_count != 0 {
                let m = mesh_of(&*mm, v5);
                let mut v8 = 0u32;
                while v8 < prim_count(m) {
                    let va = vertex_array(m);
                    let v11 = u32::from(va.count);
                    if v11.trailing_zeros() >= 2 {
                        let pos = extract_positions(va, v11);
                        let uv = extract_uvs(va, v11);
                        if !pos.is_empty() {
                            let g = self.base.global_params.borrow().clone().expect("no global params (+0x240)");
                            let f21c = self.base.st.borrow().float_params_21c[0];
                            let v13 = cvttss2si64((f21c * g.rate_scale).sqrt() * self.base.desc().base.float_278)
                                .trunc::<u32>();
                            let mut v14 = 0usize;
                            let mut v15 = 4usize;
                            loop {
                                self.dice_and_add_quad(&pos[v14..], &uv[v14..], v13, v5);
                                if v15 >= pos.len() {
                                    break;
                                }
                                v14 = v15;
                                v15 += 4;
                            }
                        }
                    }
                    v8 += 1;
                }
            }
            v5 += 1;
        }
    }

    /// Adds a quad-tri record for triangle `idx`, built from its edges through the second vertex, turned and scaled by the effect rotation and scale, with its texture corners.
    /// Adds one particle at the centroid (sum times 0.33333334), tagged with the mesh index and the quad-tri index. The return value is unused.
    pub fn add_triangle(&self, positions: &[Vector3], uvs: &[Vector2], triangle: &[i32; 3], mesh_index: u32) {
        let (r, s, t) = {
            let st = self.base.st.borrow();
            (
                st.xf_effect.rot.rows,
                st.xf_effect.trans_scale[3],
                [st.xf_effect.trans_scale[0], st.xf_effect.trans_scale[1], st.xf_effect.trans_scale[2]],
            )
        };
        let ix = |i: i32| (i as isize).cast_unsigned();
        let (v9, v10, v18) = (ix(triangle[0]), ix(triangle[1]), ix(triangle[2]));
        let v7 = r[1].x;
        let v8 = r[1].y;
        let v11 = positions[v9].x;
        let v12 = positions[v9].y;
        let v13 = positions[v10].x;
        let v14 = positions[v10].y;
        let v15 = v11 - v13;
        let v16 = v12 - v14;
        let v17 = positions[v9].z - positions[v10].z;
        let v19 = positions[v18].x;
        let v20 = positions[v18].y;
        let v21 = v19 - v13;
        let v22 = v20 - v14;
        let v23 = positions[v18].z - positions[v10].z;
        let v24 = v15 + v21;
        let v25 = v16 + v22;
        let v26 = v17 + v23;
        let v27 = v24 * 0.333_333_34f32;
        let v28 = v25 * 0.333_333_34f32;
        let v29 = v26 * 0.333_333_34f32;
        let v30 = v7 * v15 + v8 * v16;
        let v31 = r[1].z;
        let v32 = v31 * v17 + v30;
        let v33 = r[2].x;
        let v34 = v33 * v15;
        let v35 = r[2].y;
        let v36 = v35 * v16 + v34;
        let v37 = r[2].z;
        let v38 = v37 * v17 + v36;
        let v39 = r[0].x;
        let v40 = v21 * v39;
        let v41 = v21 * v7;
        let v42 = v21 * v33;
        let v43 = v15 * v39;
        let v44 = r[0].y;
        let v45 = v22 * v8;
        let v46 = v22 * v35;
        let v47 = v16 * v44;
        let v48 = v22 * v44 + v40;
        let v49 = v45 + v41;
        let v50 = v46 + v42;
        let v51 = v47 + v43;
        let v52 = r[0].z;
        let v53 = v23 * v31;
        let v54 = v23 * v37;
        let v55 = v17 * v52;
        let v56 = v23 * v52 + v48;
        let v57 = v53 + v49;
        let v58 = v54 + v50;
        let v59 = v55 + v51;
        let v60 = v39 * v27 + v44 * v28 + v52 * v29;
        let v61 = v7 * v27;
        let v62 = v8 * v28 + v61 + v31 * v29;
        let v63 = v27 * v33 + v28 * v35 + v29 * v37;
        let v64 = v39 * v13;
        let v65 = v44 * v14;
        let v66 = v65 + v64;
        let v67 = v52 * positions[v10].z + v66;
        let v68 = v7 * v13 + v8 * v14;
        let v69 = v32 * s;
        let v70 = v38 * s;
        let v71 = v60 * s;
        let v72 = v62 * s;
        let v73 = v63 * s;
        let v74 = v31 * positions[v10].z + v68;
        let v75 = v33 * v13;
        let v76 = v35 * v14;
        let v77 = v76 + v75;
        let v78 = v37 * positions[v10].z + v77;
        let v79 = v67 * s;
        let v80 = v74 * s;
        let v81 = v78 * s;
        let v82 = s * v56;
        let v83 = s * v57;
        let v84 = s * v58;
        let v85 = s * v59;
        let v86 = v79 + t[0];
        let v87 = v80 + t[1];
        let v88 = v81 + t[2];
        let v89 = uvs[v10].x;
        let v90 = uvs[v10].y;
        let v91 = uvs[v18];
        let v92 = uvs[v9].x;
        let v93 = v91.y;
        let v94 = uvs[v9].y;
        let v95 = uvs[v10];
        let v100 = v95.y;
        let v101 = v91.x - v95.x;
        let v102 = v92 - v89;
        let v103 = v94 - v90;
        let v104 = v93 - v100 + v100;
        let v105 = v102 + v89;
        let v106 = v103 + v90;
        let q = QuadTri {
            f: [-v71, -v72, -v73, v82, v83, v84, v85, v69, v70],
            uv: [Vector2 { x: v89, y: v90 }, Vector2 { x: v101 + v95.x, y: v104 }, Vector2 { x: v105, y: v106 }],
        };
        let v107 = {
            let mut gs = self.gs.borrow_mut();
            let i = gs.quad_tris.len().trunc::<u32>();
            gs.quad_tris.push(q);
            i
        };
        let pos = Vector3 { x: v71 + v86, y: v72 + v87, z: v73 + v88 };
        let p = self.create_particle_at(&pos);
        self.add_gs_particle(p, mesh_index, v107);
    }

    /// Splits a triangle recursively. Computes the three edge lengths (edge k runs from vertex k).
    /// If `x1` is greater than the longest edge, the triangle is added as is. Ties go to the later of the first two edges, then to the third unless the larger of the first two beats it.
    /// Otherwise the midpoint of the longest edge, with its uv midpoint, is pushed and the two halves are recursed in order.
    pub fn dice_and_add_triangle(
        &self,
        positions: &mut Vec<Vector3>,
        uvs: &mut Vec<Vector2>,
        triangle: &[i32; 3],
        mesh_index: u32,
        max_edge: f32,
    ) {
        let ix = |i: i32| (i as isize).cast_unsigned();
        let (v6, v7, v8) = (ix(triangle[1]), ix(triangle[0]), ix(triangle[2]));
        let v9 = &*positions;
        let v10 = v9[v6].x;
        let v11 = v9[v6].y;
        let v12 = v9[v7].x;
        let v13 = v9[v7].y;
        let v14 = v11 - v13;
        let v15 = v9[v6].z;
        let v16 = v9[v7].z;
        let v17 = v15 - v16;
        let v18 = v10 - v12;
        let v19 = v14 * v14;
        let v20 = v17 * v17;
        let v21 = (v20 + (v19 + v18 * v18)).sqrt();
        let v22 = v13 - v9[v8].y;
        let v23 = v9[v8].y - v11;
        let v24 = v16 - v9[v8].z;
        let v25 = v12 - v9[v8].x;
        let v26 = v9[v8].z - v15;
        let v27 = v9[v8].x - v10;
        let v28 = v23 * v23;
        let v29 = v26 * v26;
        let v30 = (v29 + (v28 + v27 * v27)).sqrt();
        let v31 = v22 * v22;
        let v32 = v24 * v24;
        let v33 = (v32 + (v31 + v25 * v25)).sqrt();
        let len = [v21, v30, v33];
        let v35 = usize::from(!(v21 > v30));
        let v36 = if (if v21 > v30 { v21 } else { v30 }) > v33 { v35 } else { 2 };
        if max_edge > len[v36] {
            self.add_triangle(positions, uvs, triangle, mesh_index);
            return;
        }
        let v39 = triangle[v36];
        let v40 = triangle[(v36 + 1) % 3];
        let v41 = triangle[(v36 + 2) % 3];
        let v55 = positions.len().trunc::<i32>();
        let (v44, v45) = (ix(v39), ix(v40));
        let v48 = positions[v44].x + positions[v45].x;
        let v49 = positions[v44].y + positions[v45].y;
        let v50 = positions[v44].z + positions[v45].z;
        positions.push(Vector3 { x: v48 * 0.5f32, y: v49 * 0.5f32, z: v50 * 0.5f32 });
        let v59 = uvs[v44].x + uvs[v45].x;
        let v60 = uvs[v44].y + uvs[v45].y;
        uvs.push(Vector2 { x: v59 * 0.5f32, y: v60 * 0.5f32 });
        self.dice_and_add_triangle(positions, uvs, &[v39, v55, v41], mesh_index, max_edge);
        self.dice_and_add_triangle(positions, uvs, &[v55, v40, v41], mesh_index, max_edge);
    }

    /// Rebuilds the triangle list from the model. Empties the list.
    /// For each mesh whose material has layers and each primitive, extracts all positions and uvs of the vertex array and dices every triangle the iterator yields, using the threshold `16.0 / (sqrtf(the scale value * params.f0) *
    /// desc.f278)`.
    pub fn create_particles_from_model_triangles(&self) {
        self.gs.borrow_mut().quad_tris.clear();
        let mm = self.mesh.borrow().clone().expect("CreateParticlesFromModelTriangles: no mesh (+0x2e8)");
        let v5 = mm.mesh_count().cast_unsigned();
        let mut v6 = 0u32;
        while v6 < v5 {
            if material_of(&*mm, v6).layer_count != 0 {
                let m = mesh_of(&*mm, v6);
                // SAFETY: the three pointers of the mesh are the `Arc::into_raw` of its vertex, index and primitive arrays; each `arc_of` takes its own count.
                let (vertices, indices, prims) =
                    (unsafe { arc_of(m.vertices) }, unsafe { arc_of(m.indices) }, unsafe { arc_of(m.primitives) });
                let res = ResMesh { vertices, indices, prims };
                let count = prim_count(m);
                let mut v11 = 0u32;
                while v11 < count {
                    let va = vertex_array(m);
                    let v14 = u32::from(va.count);
                    let mut it = TriangleIterator::new(&res, v11 as usize).expect("cS3DTriangleIterator::Init");
                    let mut pos = extract_positions(va, v14);
                    let mut uv = extract_uvs(va, v14);
                    let g = self.base.global_params.borrow().clone().expect("no global params (+0x240)");
                    let f21c = self.base.st.borrow().float_params_21c[0];
                    let thr = 16.0f32 / ((f21c * g.rate_scale).sqrt() * self.base.desc().base.float_278);
                    while let Some(tri) = it.next_triangle_indices() {
                        self.dice_and_add_triangle(&mut pos, &mut uv, &tri, v6, thr);
                    }
                    v11 += 1;
                }
            }
            v6 += 1;
        }
    }

    /// Applies a description only if its flag bit 0 (`base.f10`) is set. Stores it, taking a reference and releasing the old one. Clears one more state field and sets the draw mode.
    /// Sets a rate field to `1.0 / max(a size field, 1e-6)` (f32 division, stored as a double), another field to -1, the colour fields to 1.0, `particles_created` to 0, and `use_quads` to 0 (triangles). Zeroes a range of state fields and
    /// sets `explosion_scale` to `f148 * f148 * 1024`.
    /// If the description has a model id (not 0 or -1), sets the geometry source from that id and sets the explosion point to the effect translation.
    pub fn set_description_impl(&self, desc: &Rc<FxParticlesDescription>) {
        if desc.base.qword_10 & 1 == 0 {
            return;
        }
        let same = self.base.description.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, desc));
        if !same {
            desc.add_ref();
            let old = self.base.description.replace(Some(desc.clone()));
            if let Some(o) = old {
                o.release();
            }
        }
        self.base.st.borrow_mut().emission_suppressed = 0;
        let db = &desc.base;
        self.base.set_draw_mode(u32::from(db.byte_12c));
        {
            let mut st = self.base.st.borrow_mut();
            let m = if db.float_20 > 1e-6f32 { db.float_20 } else { 1e-6f32 };
            st.emission_rate = f64::from(1.0f32 / m);
            st.frame_counter = -1;
            st.float_params_21c[2] = 1.0;
            st.float_params_21c[3] = 1.0;
            st.color = [1.0; 3];
        }
        {
            let mut gs = self.gs.borrow_mut();
            gs.particles_created = 0;
            gs.use_quads = 0;
        }
        {
            let mut st = self.base.st.borrow_mut();
            st.emitter_center = [0.0; 3];
            st.emitter_box = [0.0; 6];
        }
        self.gs.borrow_mut().explosion_scale = db.float_148 * db.float_148 * 1024.0f32;
        if db.dword_128.wrapping_add(1) >= 2 {
            self.set_geometry_source_id(db.dword_128);
            let t = self.base.st.borrow().xf_effect.trans_scale;
            self.gs.borrow_mut().explosion_point = [t[0], t[1], t[2]];
        }
    }

    /// Sets the model: its mesh-and-material interface, queried from the model, becomes the geometry source.
    /// Then takes the model's world bounds into a box that starts with min (1, 1, 1) and max 0. The explosion point is the box's centre in x and z, and `(max.y - min.y) * 0.1 + min.y` in y.
    pub fn set_model_impl(&self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        let mm = model.and_then(|m| m.as_mesh_and_material());
        self.set_geometry_source(mm.as_ref());
        drop(mm);
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        model.expect("SetModel: null model (the original calls GetWorldBounds through it)").get_world_bounds(&mut bb);
        let v3 = bb.min.x;
        let v4 = bb.min.y;
        let v5 = v3 + bb.max.x;
        let v6 = bb.max.y;
        let v7 = bb.min.z + bb.max.z;
        let v8 = v5 * 0.5f32;
        let v9 = v7 * 0.5f32;
        let mut gs = self.gs.borrow_mut();
        gs.explosion_point[0] = v8;
        gs.explosion_point[2] = v9;
        gs.explosion_point[1] = (v6 - v4) * 0.1f32 + v4;
    }

    /// Sets the explosion point from a view direction. Moves every mesh position (all meshes, all primitives) by the effect translation, transformed through the source transform (rotation, scale, translation), and projects them on `dir`.
    /// The explosion point becomes `pos + dir * ((min + max) * 0.5 - dot(dir, pos) + view_offset)`.
    /// Does nothing without a mesh, meshes or positions.
    pub fn set_explosion_point_from_view_dir(&self, eye: &Vector3, view_dir: &Vector3) {
        let Some(mm) = self.mesh.borrow().clone() else { return };
        let mut pts: Vec<Vector3> = Vec::new();
        let mesh_total = mm.mesh_count().cast_unsigned();
        if mesh_total == 0 {
            return;
        }
        let mut mesh_idx = 0u32;
        let mut vert_off = 0i32;
        loop {
            let m = mesh_of(&*mm, mesh_idx);
            let mut prim_idx = 0u32;
            while prim_idx < prim_count(m) {
                let va = vertex_array(m);
                let start = (vert_off as isize).cast_unsigned();
                pts.resize(va.count as usize + start, Vector3::default());
                let e = extract_positions(va, u32::from(va.count));
                pts[start..start + e.len()].copy_from_slice(&e);
                vert_off += i32::from(va.count);
                prim_idx += 1;
            }
            mesh_idx += 1;
            if mesh_idx >= mesh_total {
                break;
            }
        }
        if pts.is_empty() {
            return;
        }
        let (t1, x2) = {
            let st = self.base.st.borrow();
            (st.xf_effect.trans_scale, st.xf_source.clone())
        };
        let r = x2.rot.rows;
        let (tx, ty, tz) = (t1[0], t1[1], t1[2]);
        let rot_dot = tx * r[1].x + ty * r[1].y + tz * r[1].z;
        let m0x = r[0].x;
        let m2x_tx = r[2].x * tx;
        let m0x_tx = m0x * tx;
        let m0y = r[0].y;
        let m2y = r[2].y;
        let m0y_ty = m0y * ty;
        let m2y_sum = m2y * ty + m2x_tx;
        let x_sum = m0y_ty + m0x_tx;
        let m0z = r[0].z;
        let m2z = r[2].z;
        let m0z_tz = m0z * tz;
        let z_sum = m2z * tz + m2y_sum;
        let y_sum = m0z_tz + x_sum;
        let scale = x2.trans_scale[3];
        let dot_scale = rot_dot * scale;
        let scale_z = scale * z_sum;
        let scale_y = scale * y_sum;
        let ty_out = dot_scale + x2.trans_scale[1];
        let tx_base = x2.trans_scale[0];
        let tz_out = x2.trans_scale[2] + scale_z;
        let tx_out = tx_base + scale_y;
        let px = pts[0].x + tx_out;
        let py = pts[0].y + ty_out;
        let pz = tz_out + pts[0].z;
        let (pt_x, pt_y, out_idx) = (view_dir.x, view_dir.y, view_dir.z);
        let pt_z = px * pt_x + py * pt_y;
        let mut cur_idx = pz * out_idx + pt_z;
        let mut count = cur_idx;
        for p in &pts[1..] {
            let n_pts = p.y + ty_out;
            let mx = p.z + tz_out;
            let my = p.x + tx_out;
            let mz = n_pts * pt_y;
            let dx = mx * out_idx + (mz + my * pt_x);
            count = if count < dx { count } else { dx };
            cur_idx = if cur_idx > dx { cur_idx } else { dx };
        }
        let dy = cur_idx + count;
        let (dz, proj, lo) = (eye.x, eye.y, eye.z);
        let scale_f = pt_x * dz;
        let off_f = pt_y * proj;
        let lim = off_f + scale_f;
        let hi = out_idx * lo;
        let mid = hi + lim;
        let view_offset = self.gs.borrow().view_offset;
        let span = dy * 0.5f32 - mid + view_offset;
        let min_v = pt_x * span;
        let max_v = pt_y * span;
        let k = span * out_idx;
        self.gs.borrow_mut().explosion_point = [min_v + dz, max_v + proj, k + lo];
    }

    /// Handles float parameters. Type 8 sets the explosion point, type 257 sets `view_offset`, and type 9 sets the explosion point from the view direction (params 0..3 and 3..6). These return true.
    /// Other types go to the base.
    pub fn set_float_params_impl(&self, ty: VisualEffectParamType, p: &[f32]) -> bool {
        match ty.0 {
            8 => {
                self.gs.borrow_mut().explosion_point = [p[0], p[1], p[2]];
                true
            }
            257 => {
                self.gs.borrow_mut().view_offset = p[0];
                true
            }
            9 => {
                let a = Vector3 { x: p[0], y: p[1], z: p[2] };
                let b = Vector3 { x: p[3], y: p[4], z: p[5] };
                self.set_explosion_point_from_view_dir(&a, &b);
                true
            }
            _ => self.base.set_float_params_impl(self, ty, p),
        }
    }

    /// Frees the particle if it is not null.
    pub fn destroy_particle_impl(&self, p: Option<Box<EffectsParticle>>) {
        if let Some(p) = p {
            self.particle_f44.borrow_mut().remove(&(&raw const *p as usize));
            drop(p);
        }
    }

    /// Generates new particles each step. With a mesh and no start transition, a pending delay is counted down by the last dt and, while positive, keeps the effect alive. The rest of dt carries on.
    /// On the first step (pool not yet built and the timer at 0.0), the front and force are reset and particles are created, as quads or triangles by `use_quads`.
    /// Then the previous front (`front_at_last_spawn`) is set to the current one, and the timer advances to `v = dt * rate + timer`, capped below 1.0 (0.9999). If no particles remain, it stops.
    /// Without a mesh or with a transition, it stops if it has started.
    pub fn generate_new_particles_impl(&self) {
        let has_mesh = self.mesh.borrow().is_some();
        if has_mesh && self.base.st.borrow().start_transition == 0 {
            let mut timer = self.base.st.borrow().frame_dt;
            let delay = self.base.st.borrow().wait_remaining;
            if delay > 0.0 {
                let left = delay - timer;
                self.base.st.borrow_mut().wait_remaining = left;
                if left > 0.0 {
                    self.base.sim.particle_count.set(1);
                    return;
                }
                timer = -left;
            }
            let first = self.gs.borrow().particles_created == 0 && self.base.st.borrow().emission_accumulator == 0.0;
            if first {
                let quads = {
                    let mut gs = self.gs.borrow_mut();
                    gs.explosion_front = 0.0;
                    gs.curve_force = 0.0;
                    gs.particles_created = 1;
                    gs.use_quads != 0
                };
                if quads {
                    self.create_particles_from_model_quads();
                } else {
                    self.create_particles_from_model_triangles();
                }
            }
            {
                let mut gs = self.gs.borrow_mut();
                gs.front_at_last_spawn = gs.explosion_front;
            }
            {
                let mut st = self.base.st.borrow_mut();
                let next_timer = f64::from(timer) * st.emission_rate + st.emission_accumulator;
                st.emission_accumulator = if 1.0 <= next_timer { 0.999_899_983_406_066_9 } else { next_timer };
            }
            if self.base.sim.particle_count.get() != 0 {
                return;
            }
        } else if !self.base.is_started_impl() {
            return;
        }
        self.base.stop_impl(self, VisualEffectTransitionType(0));
    }

    /// Updates one particle's physics. Without an explosion speed, the base physics apply.
    /// Once per frame the front advances (`explosion_front += speed * dt`) and the force is the curve value at the timer, floored and linearly interpolated between entries.
    /// A resting particle (age 0) that the front has not reached stays and returns true.
    /// Otherwise it ages. Past its life it is marked dead and returns false. Otherwise it applies gravity, wind, the push of the front along the direction from the explosion point, and drag, then steps its midpoint position.
    /// A curve with no entries panics. `expf` is the Rust standard-library function.
    pub fn update_particle_physics_impl(&self, particle: &mut EffectsParticle, dt: f32) -> bool {
        let d = self.base.desc();
        let db = &d.base;
        let base_speed = db.float_298;
        if base_speed == 0.0 {
            // Calls the base's physics update directly.
            return self.base.update_particle_physics_impl(particle, dt);
        }
        let f178 = self.base.st.borrow().emission_accumulator;
        let f210 = self.base.st.borrow().vec_210;
        let mut gs = self.gs.borrow_mut();
        let front = gs.explosion_front;
        if gs.front_at_last_spawn == front {
            gs.explosion_front = base_speed * dt + front;
            let force = curve_force_at(&db.floats_2a0, f178);
            gs.curve_force = force;
        }
        let front_now = gs.explosion_front;
        let age = f32::from_bits(particle.base.words_4[0]);
        let px = particle.base.position_c.x;
        let dx = px - gs.explosion_point[0];
        let (v26x, v26y) = (particle.base.position_c.y, particle.base.position_c.z);
        let dz = v26y - gs.explosion_point[2];
        let dy = v26x - gs.explosion_point[1];
        let dx_sq = dx * dx;
        let dz_sq = dz * dz;
        let dist_sq = dz_sq + (dx_sq + dy * dy);
        let dist = (if 0.0001f32 > dist_sq { 0.0001f32 } else { dist_sq }).sqrt();
        if !(age > 0.0) && !(front_now > dist) {
            return true;
        }
        let new_age = age + dt;
        particle.base.words_4[0] = new_age.to_bits();
        if !(new_age >= f32::from_bits(particle.base.words_4[1])) {
            let spacing = db.float_29c;
            let inv_spacing = 1.0f32 / db.float_2b8;
            let d_last = (gs.front_at_last_spawn - dist) / spacing;
            let d_now = (gs.explosion_front - dist) / spacing;
            let t_last = if 0.0f32 > d_last { 0.0f32 } else { d_last };
            let t_now = if 0.0f32 > d_now { 0.0f32 } else { d_now };
            let u_last = -1.0f32 + inv_spacing;
            let u_now = (u_last + t_last) * inv_spacing;
            let w_last = -db.float_2b8;
            let w_now = framework::x86_libm::expf(t_last * w_last);
            let s_last = w_now * u_now;
            let s_now = (u_last + t_now) * inv_spacing;
            let r_last = framework::x86_libm::expf(w_last * t_now);
            let r_now = r_last * s_now - s_last;
            let q_last = pget(particle, 0x1c);
            let q_now = pget(particle, 0x20);
            let k_last = pget(particle, 0x24);
            let k_now = db.float_138 * dt;
            let m_last = db.float_13c * dt;
            let m_now = db.float_140 * dt;
            let j_last = k_now + q_last;
            let j_now = m_last + q_now;
            let h_last = m_now + k_last;
            let h_now = db.float_144 * f210[0] * dt + j_last;
            let g_last = db.float_144 * f210[1] * dt + j_now;
            let g_now = db.float_144 * f210[2] * dt + h_last;
            let e_last = r_now * gs.curve_force / dist;
            let e_now = dx * e_last;
            let c_last = dy * e_last;
            let c_now = dz * e_last;
            let w2 = e_now + h_now;
            let w3 = c_last + g_last;
            let w4 = c_now + g_now;
            let w5 = 1.0f32 - db.float_158 * dt;
            let w6 = w2 * w5;
            let w7 = w3 * w5;
            let w8 = w5 * w4;
            pset(particle, 0x1c, w6);
            pset(particle, 0x20, w7);
            pset(particle, 0x24, w8);
            let w9 = w6 + q_last;
            let w10 = w7 + q_now;
            let w11 = w8 + k_last;
            let w12 = dt * 0.5f32;
            let w13 = w9 * w12;
            let w14 = w10 * w12;
            let w15 = w12 * w11;
            particle.base.position_c.x = px + w13;
            particle.base.position_c.y = w14 + v26x;
            particle.base.position_c.z = v26y + w15;
            return true;
        }
        particle.base.alive = 0;
        false
    }
}

// ============================================================ R-O1-01b: render and destructor

/// Draw attributes as built by `RenderActiveParticles`: a 20-byte record with the flags word zeroed and four floats set to 1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GSDrawAttributes {
    pub flags: u16,
    pub color: [f32; 4],
}

impl GSDrawAttributes {
    /// The five words read by the render-state call: the flags (low byte of the first word) and the four floats, by bit pattern.
    /// Bytes 2 and 3 of the first word are zero here. The render-state call never reads them.
    pub fn words(&self) -> [u32; 5] {
        [
            u32::from(self.flags),
            self.color[0].to_bits(),
            self.color[1].to_bits(),
            self.color[2].to_bits(),
            self.color[3].to_bits(),
        ]
    }
}

/// The driver's vertex-buffer extension interface, as `RenderActiveParticlesVB` calls it (QI
/// 164464377, the methods of the original primitive manager). The effect's object field is an
/// `Rc<dyn Object>`:
/// The interface lookup by type (IID [`IID_DRIVER_VERTEX_BUFFER_EXTENSION`]) gives the
/// `Rc<dyn DriverVertexBufferExtension>`.
pub trait DriverVertexBufferExtension {
    /// Returns the maximum vertex count of a buffer.
    fn max_vertices(&self, buffer: u32) -> u32;
    /// Locks `count` vertices (`CANONICAL_VERTEX_SIZE` bytes each) and returns them, or null on failure.
    fn get_vertices(&self, buffer: u32, count: u32) -> *mut u8;
    /// Releases the locked vertex buffer.
    fn release_vertices(&self, buffer: u32);
    /// Draws primitives of the given type and count, using the indices and vertex data.
    fn draw_prims_indexed(&self, buffer: u32, prim: i32, count: u32, indices: &[u16], vertices: *mut u8, bytes: u32);
}

/// `IID_cGDriverVertexBufferExtension` (`graphic::wgpu_driver` `VERTEX_BUFFER_EXTENSION`).
pub const IID_DRIVER_VERTEX_BUFFER_EXTENSION: u32 = 164_464_377;

framework::interface_id!(dyn DriverVertexBufferExtension = IID_DRIVER_VERTEX_BUFFER_EXTENSION);

/// FVF 0x242 (XYZ, diffuse and two texture coordinate sets) is 32 bytes.
const FVF_0X242_SIZE: u32 = 32;

/// Floor of a curve lookup position, computed with the 12582912.0 rounding trick: rounds `x` to nearest, then subtracts one unless `x` was already an integer.
fn floor_index(x: f32) -> u32 {
    let b = ((x + -0.5f32) + 12_582_912.0f32).to_bits();
    let lo = b.wrapping_sub(0x4b40_0000);
    let hi = b.wrapping_add(0xb4c0_0001);
    if x == hi.cast_signed().to_f32_lossy() { hi } else { lo }
}

/// A float curve of the description at `t`: `n = size - 1` (u32); n == 0 gives entry 0, else
/// `x = n * t`, entry `floor(x)` plus `frac * (next - entry)` when `frac > 0`.
fn curve_at(c: &[f32], t: f32) -> f32 {
    let n = (c.len().trunc::<u32>()).wrapping_sub(1);
    if n == 0 {
        return c[0];
    }
    let x = n.to_f32_lossy() * t;
    let i = floor_index(x);
    let fr = x - i.to_f32_lossy();
    let v = c[i as usize];
    if fr > 0.0 { v + fr * (c[i.wrapping_add(1) as usize] - v) } else { v }
}

/// The colour curve (a list of `Vector3`) at `t`: `count != 1` interpolates at
/// `t * (count - 1)` as `fr * next + (1 - fr) * entry` per component.
fn color_at(c: &[Vector3], t: f32, last: f32) -> [f32; 3] {
    let n = ((c.len() * 12) as u64 >> 2).trunc::<u32>();
    let n = n.wrapping_mul(0xaaaa_aaab);
    if n == 1 {
        let v = c[0];
        return [v.x, v.y, v.z];
    }
    let x = t * last;
    let i = floor_index(x);
    let fr = x - i.to_f32_lossy();
    if fr > 0.0 {
        let w = 1.0f32 - fr;
        let a = c[i as usize];
        let (r0, g0, b0) = (w * a.x, w * a.y, w * a.z);
        let b = c[i.wrapping_add(1) as usize];
        [fr * b.x + r0, fr * b.y + g0, fr * b.z + b0]
    } else {
        let v = c[i as usize];
        [v.x, v.y, v.z]
    }
}

/// `x` in [0, 1] to a byte: the bits of `x + 49152.0` minus 0x47400000, then `c - (c >> 8)`.
fn unit_byte(x: f32) -> u32 {
    let c = (x + 49_152.0f32).to_bits().wrapping_add(0xb8c0_0000);
    c.wrapping_sub(c >> 8)
}

/// Packs four colour floats into one ARGB word.
fn pack_color(r: f32, g: f32, b: f32, a: f32) -> u32 {
    (unit_byte(r) & 0xff) | ((unit_byte(g) << 8) & 0xffff) | ((unit_byte(b) << 16) & 0xff_0000) | (unit_byte(a) << 24)
}

/// The emitter box grown by a point; the min z is returned for the caller to store after the colour
/// (as the original does).
fn grow_box(b: &mut [f32; 6], x: f32, y: f32, z: f32) -> f32 {
    if b[0] > b[3] {
        b[3] = x;
        b[4] = y;
        b[5] = z;
        b[0] = x;
        b[1] = y;
        z
    } else {
        b[3] = if b[3] > x { b[3] } else { x };
        b[0] = if b[0] < x { b[0] } else { x };
        b[4] = if b[4] > y { b[4] } else { y };
        let old_min_z = b[2];
        b[1] = if b[1] < y { b[1] } else { y };
        b[5] = if b[5] > z { b[5] } else { z };
        if old_min_z < z { old_min_z } else { z }
    }
}

/// The two edges of a `QuadTri` times `s`, turned by `ang` turns when not zero (sine and cosine of
/// `ang * 6.2831855`): returns (A, B).
fn quad_edges(q: &QuadTri, s: f32, ang: f32) -> ([f32; 3], [f32; 3]) {
    let mut a = [q.f[3] * s, q.f[4] * s, q.f[5] * s];
    let mut b = [q.f[6] * s, q.f[7] * s, s * q.f[8]];
    if ang != 0.0 {
        let (sn, cs) = framework::x86_libm::sincosf(ang * 6.283_185_5f32);
        let nb = [b[0] * cs - a[0] * sn, b[1] * cs - a[1] * sn, b[2] * cs - a[2] * sn];
        a = [a[0] * cs + b[0] * sn, a[1] * cs + b[1] * sn, a[2] * cs + b[2] * sn];
        b = nb;
    }
    (a, b)
}

fn put(v: &mut [u8], off: usize, x: f32) {
    v[off..off + 4].copy_from_slice(&x.to_le_bytes());
}

fn put_u(v: &mut [u8], off: usize, x: u32) {
    v[off..off + 4].copy_from_slice(&x.to_le_bytes());
}

/// The vertices of one particle: `stride` bytes each (0x18 `V3F_C4UB_T2F` in the pools, 0x20 in
/// the driver buffer), positions P + B, P, P + A (and P + A + B with four), the colour and the
/// cQuadTri's texture corners (uv2, uv0, uv1, uv1 + uv2 - uv0).
fn write_quad(v: &mut [u8], stride: usize, four: bool, p: [f32; 3], a: [f32; 3], b: [f32; 3], c: u32, q: &QuadTri) {
    let [uv0, uv1, uv2] = q.uv;
    put(v, 0, p[0] + b[0]);
    put(v, 4, p[1] + b[1]);
    put(v, 8, p[2] + b[2]);
    put_u(v, 0xc, c);
    put(v, 0x10, uv2.x);
    put(v, 0x14, uv2.y);
    let o = stride;
    put(v, o, p[0]);
    put(v, o + 4, p[1]);
    put(v, o + 8, p[2]);
    put_u(v, o + 0xc, c);
    put(v, o + 0x10, uv0.x);
    put(v, o + 0x14, uv0.y);
    let o = 2 * stride;
    let pa = [a[0] + p[0], a[1] + p[1], a[2] + p[2]];
    put(v, o, pa[0]);
    put(v, o + 4, pa[1]);
    put(v, o + 8, pa[2]);
    put_u(v, o + 0xc, c);
    put(v, o + 0x10, uv1.x);
    put(v, o + 0x14, uv1.y);
    if four {
        let o = 3 * stride;
        put(v, o, b[0] + pa[0]);
        put(v, o + 4, b[1] + pa[1]);
        put(v, o + 8, b[2] + pa[2]);
        put_u(v, o + 0xc, c);
        put(v, o + 0x10, (uv1.x + uv2.x) - uv0.x);
        put(v, o + 0x14, (uv1.y + uv2.y) - uv0.y);
    }
}

impl GeometrySourcedParticlesEffect {
    /// The `QuadTri` of a particle (its quad-tri index).
    fn quad_of(&self, p: &EffectsParticle) -> QuadTri {
        let k = self.particle_quad_index(p).expect("geometry-sourced particle without cQuadTri index (+0x44)");
        self.gs.borrow().quad_tris[k as usize]
    }

    /// Renders the particles. Before any particles exist (pools empty) and with a mesh, draws the model itself: its source transform times the effect transform as model transform, and each material with its mesh using attributes {0, 1, 1, 1, 1}. No particles remain.
    /// Otherwise restarts every pool, resets the box to the centre, and gives each particle one primitive in the pool of its mesh (by the mesh-index byte). Its quad-tri sits at the particle position, with edges scaled by the description size divided by 50 and turned by `0x30 * rotation` turns, where rotation
    /// is the description rotation.
    /// Its colour is the description colour times the colour curve values, and its alpha is the description alpha, all at `age / life`.
    /// Finally draws the pools that have vertices, using their texture.
    pub fn render_active_particles_impl(&self, dc: &dyn ParticlesDrawContext) {
        // Copies out before any call into the context: no RefCell of the effect is held while
        // the draw context or the mesh-and-material run.
        let mesh = self.mesh.borrow().clone();
        let particles_created = self.gs.borrow().particles_created;
        if let (0, Some(mm)) = (particles_created, mesh) {
            let mut l224 = {
                let st = self.base.st.borrow();
                let mut t = st.xf_source.clone();
                t.generation = 0;
                t
            };
            let xf = self.base.st.borrow().xf_effect.clone();
            l224.mul_assign(&xf);
            dc.set_model_transform(&l224);
            let mut attrs = GSDrawAttributes { flags: 0, color: [1.0; 4] };
            if mm.mesh_count() != 0 {
                let mut i = 0u32;
                loop {
                    dc.set_render_state_material(material_of(&*mm, i), &mut attrs);
                    dc.render_mesh(mesh_of(&*mm, i));
                    i += 1;
                    if i >= mm.mesh_count().cast_unsigned() {
                        break;
                    }
                }
            }
            self.base.sim.particle_count.set(0);
            return;
        }
        for p in self.pools.borrow_mut().iter_mut() {
            p.restart_arrays();
        }
        let d = self.base.desc();
        let db = &d.base;
        {
            let mut st = self.base.st.borrow_mut();
            let c = st.emitter_center;
            st.emitter_box = [c[0], c[1], c[2], c[0], c[1], c[2]];
        }
        let tri_count = ((db.vectors_b0.len() * 12) as u64 >> 2).trunc::<u32>();
        let tri_count = tri_count.wrapping_mul(0xaaaa_aaab);
        let span = tri_count.wrapping_sub(1).to_f32_lossy();
        let tint = self.base.st.borrow().color;
        let particles = self.base.sim.particles.borrow();
        for p in particles.iter() {
            let mut pools = self.pools.borrow_mut();
            let pool = &mut pools[(p.base.word_18 & 0xff) as usize];
            let verts_per = pool.vertices_per_prim;
            pool.get_prim_indices(1);
            let v = pool.get_prim_vertices(1);
            let age = p.age();
            let rotation = pget(p, 0x30);
            let t_ratio = age / f32::from_bits(p.base.words_4[1]);
            let size = curve_at(&db.floats_110, t_ratio);
            let alpha = curve_at(&db.floats_e0, t_ratio);
            let col = color_at(&db.vectors_b0, t_ratio, span);
            let edge_x = rotation * size;
            let edge_y = alpha / 50.0f32;
            let half_size = tint[0] * col[0];
            let cos_r = col[1] * tint[1];
            let sin_r = col[2] * tint[2];
            let corner = curve_at(&db.floats_c8, t_ratio);
            let q = self.quad_of(p);
            let pos = [q.f[0] + p.base.position_c.x, q.f[1] + p.base.position_c.y, q.f[2] + p.base.position_c.z];
            let (a, b) = quad_edges(&q, edge_y, edge_x);
            let mut st = self.base.st.borrow_mut();
            let zmin = grow_box(&mut st.emitter_box, pos[0], pos[1], pos[2]);
            let c = pack_color(half_size, cos_r, sin_r, corner);
            st.emitter_box[2] = zmin;
            write_quad(v, 0x18, verts_per == 4, pos, a, b, c, &q);
        }
        drop(particles);
        let ids = self.gs.borrow().texture_ids.clone();
        let mut pools = self.pools.borrow_mut();
        for (k, pool) in pools.iter_mut().enumerate() {
            if pool.vertices_used() != 0 {
                dc.set_texture(ids[k], 0);
                dc.draw_primitive_pool(pool);
            }
        }
    }

    /// Renders particles through the vertex buffer path. The box is reset to the centre.
    /// Then, in batches of `min(max_vertices(0) / 4, remaining)` particles, the first pool is restarted with the batch's indices, and vertices are requested from the driver for vertices per primitive times the
    /// batch size (returns if null).
    /// One primitive per particle is written to the driver buffer: 32-byte vertices, the colour curve untinted, and positions twisted about the effect translation by `desc 0x15c * (y - ty)` when that is non-zero.
    /// Then the vertices are released and the indexed primitives are drawn with `IndicesUsed`, the indices, the vertices, and batch * (4 | 3) * 32 bytes.
    /// Known bug kept: the list iterator is never advanced, so every primitive of every batch is the first particle's.
    /// The ATI fast-card check always returns false, so the 56-byte vertex branch is unreachable and not ported.
    /// A `max_vertices` below 4 loops forever.
    pub fn render_active_particles_vb_with(&self, ext: &dyn DriverVertexBufferExtension) {
        let mut remaining = self.base.sim.particle_count.get();
        let max_verts = ext.max_vertices(0);
        let d = self.base.desc();
        let db = &d.base;
        {
            let mut st = self.base.st.borrow_mut();
            let c = st.emitter_center;
            st.emitter_box = [c[0], c[1], c[2], c[0], c[1], c[2]];
        }
        if remaining == 0 {
            return;
        }
        let batch_max = (max_verts >> 2).cast_signed();
        let idx_mul = ((db.vectors_b0.len() * 12) as u64 >> 2).trunc::<u32>();
        let idx_mul = idx_mul.wrapping_mul(0xaaaa_aaab);
        let inv_span = idx_mul.wrapping_sub(1).to_f32_lossy();
        let verts_per = self.pools.borrow()[0].vertices_per_prim;
        let prim_verts = if verts_per == 4 { 4u32 } else { 3 };
        let particles = self.base.sim.particles.borrow();
        let first = particles.first();
        loop {
            let batch = if batch_max <= remaining { batch_max } else { remaining };
            let vert_count = {
                let mut pools = self.pools.borrow_mut();
                pools[0].restart_arrays();
                pools[0].get_prim_indices(batch.cast_unsigned());
                pools[0].vertices_per_prim.wrapping_mul(batch.cast_unsigned())
            };
            let byte_len = (batch.cast_unsigned()).wrapping_mul(prim_verts).wrapping_mul(FVF_0X242_SIZE);
            let ptr = ext.get_vertices(0, vert_count);
            if ptr.is_null() {
                return;
            }
            // SAFETY: GetVertices locked `v17` vertices of 32 bytes (v19 bytes) for us.
            let buf = unsafe { std::slice::from_raw_parts_mut(ptr, byte_len as usize) };
            let stride = (FVF_0X242_SIZE * prim_verts) as usize;
            for k in 0..batch.cast_unsigned() {
                let p = first.expect("RenderActiveParticlesVB: +0x38 counts particles the list does not have");
                let age_ratio = p.age() / f32::from_bits(p.base.words_4[1]);
                let size_curve = curve_at(&db.floats_110, age_ratio);
                let alpha_curve = curve_at(&db.floats_e0, age_ratio);
                let col = color_at(&db.vectors_b0, age_ratio, inv_span);
                let scaled_size = alpha_curve / 50.0f32;
                let rot_curve = curve_at(&db.floats_c8, age_ratio);
                let angle = pget(p, 0x30) * size_curve;
                let q = self.quad_of(p);
                let py = q.f[1] + p.base.position_c.y;
                let mut x = p.base.position_c.x + q.f[0];
                let mut z = p.base.position_c.z + q.f[2];
                let twist = db.float_15c;
                if twist != 0.0 {
                    let t = self.base.st.borrow().xf_effect.trans_scale;
                    let dy = py - t[1];
                    let dx = x - t[0];
                    let dz = z - t[2];
                    let (sn, cs) = framework::x86_libm::sincosf(twist * dy);
                    let rx = cs * dx;
                    let rz = cs * dz;
                    let sz = sn * dz;
                    let sy = sn * dx;
                    x = (rx - sz) + t[0];
                    z = (rz + sy) + t[2];
                }
                let (a, b) = quad_edges(&q, scaled_size, angle);
                let mut st = self.base.st.borrow_mut();
                let zmin = grow_box(&mut st.emitter_box, x, py, z);
                let c = pack_color(col[0], col[1], col[2], rot_curve);
                st.emitter_box[2] = zmin;
                drop(st);
                let off = k as usize * stride;
                write_quad(
                    &mut buf[off..off + stride],
                    FVF_0X242_SIZE as usize,
                    verts_per == 4,
                    [x, py, z],
                    a,
                    b,
                    c,
                    &q,
                );
            }
            ext.release_vertices(0);
            {
                let mut pools = self.pools.borrow_mut();
                let n = pools[0].indices_used();
                let idx = pools[0].indices();
                ext.draw_prims_indexed(0, 0, n, idx, ptr, byte_len);
            }
            remaining -= batch;
            if remaining == 0 {
                return;
            }
        }
    }

    /// The vertex buffer extension as [`DriverVertexBufferExtension`] (the interface lookup).
    fn vertex_buffer_extension(&self) -> Rc<dyn DriverVertexBufferExtension> {
        let ext = self.base.vertex_buffer_extension.borrow().clone().expect("RenderActiveParticlesVB without +0x248");
        // SEAM: no driver implements this crate-local trait for GDriverVertexBufferExtension
        // (0x09cd86f9); particles_effect.rs has a second one (ParticlesVertexBufferExtension).
        framework::concrete_slot::role_of::<dyn DriverVertexBufferExtension, _>(&ext).expect(
            "+0x248 does not answer cIGZGDriverVertexBufferExtension (164464377) as DriverVertexBufferExtension",
        )
    }
}

/// Drops the effect: releases the mesh, then the texture list, the id list, the pools and the quad-tri list, in that order. The base is dropped after this.
impl Drop for GeometrySourcedParticlesEffect {
    fn drop(&mut self) {
        drop(self.mesh.get_mut().take());
        self.textures.get_mut().clear();
        let gs = self.gs.get_mut();
        gs.texture_ids = Vec::new();
        self.pools.get_mut().clear();
        self.gs.get_mut().quad_tris = Vec::new();
        self.particle_f44.get_mut().clear();
    }
}

impl ParticlesEffectVirtuals for GeometrySourcedParticlesEffect {
    fn effect(&self) -> &ParticlesEffect {
        &self.base
    }
    /// Trait entry point for initialisation; same as [`Self::init_impl`].
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) {
        self.shutdown_impl();
    }
    fn set_model(&self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        self.set_model_impl(model);
    }
    fn generate_new_particles(&self) {
        self.generate_new_particles_impl();
    }
    fn destroy_particle(&self, p: Option<Box<EffectsParticle>>) {
        self.destroy_particle_impl(p);
    }
    fn update_particle_physics(&self, p: &mut EffectsParticle, dt: f32) -> bool {
        self.update_particle_physics_impl(p, dt)
    }
    fn render_active_particles(&self, dc: &dyn ParticlesDrawContext) {
        self.render_active_particles_impl(dc);
    }
    /// The `DrawContext` is not used.
    fn render_active_particles_vb(&self, _dc: &dyn ParticlesDrawContext) {
        let ext = self.vertex_buffer_extension();
        self.render_active_particles_vb_with(&*ext);
    }
}

/// The force curve sampled at the fraction of `f178` (the emission accumulator): the curve's entries
/// spread over [0, 1), linear between two entries. A curve with no entries panics.
///
/// The fraction comes from round-to-nearest tricks on f32. An accumulator just below a whole number
/// rounds to that number in f32, so the fraction can come out a hair below zero and the index -1 (and,
/// symmetrically, one past the last entry). The index is clamped to the curve: an accumulator of
/// 2.999999999 panicked here with index 4294967295 while a lot was bulldozed.
fn curve_force_at(curve: &[f32], f178: f64) -> f32 {
    let curve_len = (curve.len() as u64).trunc::<u32>();
    let last_idx = curve_len.wrapping_sub(1);
    if last_idx == 0 {
        return curve[0];
    }
    let idx_f = f178.to_f32_lossy();
    let b = ((-0.5f32 + idx_f) + 12_582_912.0f32).to_bits();
    let hi = b.wrapping_sub(0x4b3f_ffff);
    let lo = b.wrapping_add(0xb4c0_0000);
    let fl = if hi.cast_signed().to_f32_lossy() == idx_f { hi } else { lo };
    let idx_x = (last_idx.to_f32_lossy()) * ((f178 - f64::from(fl.cast_signed())).to_f32_lossy());
    let b = ((-0.5f32 + idx_x) + 12_582_912.0f32).to_bits();
    let lo = b.wrapping_sub(0x4b40_0000);
    let hi = b.wrapping_add(0xb4c0_0001);
    let lo_idx = if idx_x == hi.cast_signed().to_f32_lossy() { hi } else { lo };
    let lo_idx = lo_idx.cast_signed().clamp(0, last_idx.cast_signed()).cast_unsigned();
    let frac = idx_x - lo_idx.to_f32_lossy();
    let mut force = curve[lo_idx as usize];
    if frac > 0.0 && lo_idx < last_idx {
        force += frac * (curve[lo_idx as usize + 1] - force);
    }
    force
}

#[cfg(test)]
mod tests_render_active_particles;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn curve_force_never_indexes_outside_the_curve() {
        let curve = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        // Just below a whole number: f32 rounds the accumulator up, the fraction is a hair below zero.
        for f in [2.999_999_999, 3.0 - 1e-12, 0.999_999_99, 41.999_999_9, 3.0, 3.5, 3.999_999, 0.0] {
            let v = curve_force_at(&curve, f);
            assert!((1.0..=7.0).contains(&v), "{f}: {v}");
        }
        assert_eq!(curve_force_at(&curve, 3.0), 1.0);
        assert!((curve_force_at(&curve, 3.5) - 4.0).abs() < 1e-4);
        assert_eq!(curve_force_at(&[9.0], 2.999_999_999), 9.0);
    }

    #[test]
    fn state_record_is_send_and_sync() {
        assert_send_sync::<GeometrySourcedState>();
    }

    #[test]
    fn default_state_is_empty_and_scoped_updates_do_not_conflict() {
        let gs = RefCell::new(GeometrySourcedState::default());
        assert!(gs.borrow().quad_tris.is_empty());
        assert_eq!(gs.borrow().use_quads, 0);
        let scale = gs.borrow().explosion_scale + 10.0;
        gs.borrow_mut().explosion_scale = scale;
        assert_eq!(gs.borrow().explosion_scale, scale);
    }
}
