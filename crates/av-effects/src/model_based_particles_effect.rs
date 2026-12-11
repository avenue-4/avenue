//! Model processor for particle effects. It extends the av_scene3d model processor and holds a pointer to the particle description.

use av_api::prelude::ctx;
use std::rc::Rc;

use ::av_scene3d::model_processor::ModelProcessor;
use ::av_scene3d::res_model::VertexArray;
use graphic::simgl_help::vertex_format::pack_standard_vertex_format;

use crate::brush_effect::floor_magic;
use crate::particles_description::FxParticlesDescription;

/// `EffectsModelProcessor` (sizeof 0x88).
pub struct EffectsModelProcessor {
    /// The underlying 3D model processor that this processor builds on, `ModelProcessor`.
    pub base: ModelProcessor,
    /// The particles' description, read only by `deform_model`.
    pub description: Option<Rc<FxParticlesDescription>>,
}

impl EffectsModelProcessor {
    /// Deforms the model for time `t`. Without normals it first creates vertex normals.
    /// With `s = d.f178 * t`, the UV offset is `a = d.f17c * s` and `b = s * d.f180` minus the largest
    /// multiple of 8 not above it (`floor(a * 0.125) << 3`, floor via the magic-number trick).
    /// For each mesh whose saved array has the standard packed vertex format 2, it gets the mesh from the
    /// model instance and, for each saved vertex (stride 20: position, uv), writes into the
    /// mesh array (stride 24):
    /// - the position: for each wiggle it adds `amp * sine(dir.x*x + dir.y*y + dir.z*z + f0*t)`,
    ///   using the original position in the product and writing after each wiggle;
    /// - uv + (a, b);
    /// - if the colour table is not empty, the colour alpha byte. With n entries, n == 1 gives `c[0]`;
    ///   otherwise `x = (n-1) * (((f18c*nz + (nx*f184 + f188*ny)) + 1) * 0.5)` using the vertex normal,
    ///   interpolated between `c[floor(x)]` and the next entry when the fraction is > 0. Then
    ///   `v = bits(c + 49152.0) - 0x47400000` and the byte is `v - (v >> 8)`.
    ///   The return value is meaningless and is not produced here; the function returns nothing.
    ///   Unlike the original game, a table index outside its range (normal outside [-1, 1]) panics here,
    ///   where it would read foreign memory. A freed mesh pointer also panics, where it would otherwise
    ///   write into freed memory. The sine comes from the arm64 math library, checked bit by bit against
    ///   reference values.
    pub fn deform_model(&mut self, t: f32) {
        if self.base.normals.is_empty() {
            self.base.create_vertex_normals();
        }
        let d = &self.description.as_ref().expect("DeformModel without a description (+0x80 null)").base;
        let s = d.float_178 * t;
        let a = d.float_17c * s;
        let b = s * d.float_180;
        let fa = floor_magic(a * 0.125);
        let fb = floor_magic(0.125 * b);
        if self.base.saved.is_empty() {
            return;
        }
        let du = a - fa.wrapping_shl(3).to_f32_lossy();
        let dv = b - fb.wrapping_shl(3).to_f32_lossy();
        let packed2 = pack_standard_vertex_format(2);
        let mut i = 0usize;
        loop {
            let src = self.base.saved[i].as_ref().expect("saved array null (+0x18)").clone();
            if src.format == packed2 {
                let m = self
                    .base
                    .mesh
                    .clone()
                    .or_else(|| self.base.released_mesh.as_ref().and_then(std::rc::Weak::upgrade))
                    .expect("DeformModel without mesh (+0x08)");
                let mesh = m.mesh_mut(i.trunc::<u32>());
                if src.count != 0 && src.data.len() >= (src.count as usize) * 20 {
                    // SAFETY: `Mesh(i)` is an interior pointer of the live mesh-and-material.
                    let dst = unsafe { (*mesh).vertices.cast::<VertexArray>() };
                    // SAFETY: `f0` is the vertex array of that mesh (av_iface convention) and no other reference to it is live here.
                    let dst = unsafe { &mut (*dst).data };
                    let mut k = 0usize;
                    // Skip a mesh whose vertex array is smaller than the source count.
                    while dst.len() >= (src.count as usize) * 24 {
                        let rd =
                            |o: usize| f32::from_le_bytes(src.data[k * 20 + o..k * 20 + o + 4].try_into().unwrap());
                        let o = k * 24;
                        let (x0, y0, z0) = (rd(0), rd(4), rd(8));
                        dst[o..o + 12].copy_from_slice(&src.data[k * 20..k * 20 + 12]);
                        let (mut x, mut y, mut z) = (x0, y0, z0);
                        for w in &d.wiggles {
                            let sn =
                                sinf(((w.vector_4.x * x0 + w.vector_4.y * y0) + w.vector_4.z * z0) + w.value_0 * t);
                            x += w.vector_10.x * sn;
                            y += w.vector_10.y * sn;
                            z += sn * w.vector_10.z;
                            dst[o..o + 4].copy_from_slice(&x.to_le_bytes());
                            dst[o + 4..o + 8].copy_from_slice(&y.to_le_bytes());
                            dst[o + 8..o + 12].copy_from_slice(&z.to_le_bytes());
                        }
                        let u = rd(12) + du;
                        let v = rd(16) + dv;
                        dst[o + 16..o + 20].copy_from_slice(&u.to_le_bytes());
                        dst[o + 20..o + 24].copy_from_slice(&v.to_le_bytes());
                        let c = &d.floats_190;
                        if !c.is_empty() {
                            let n1 = (c.len().trunc::<u32>()).wrapping_sub(1);
                            let val = if n1 == 0 {
                                c[0]
                            } else if let Some(nrm) = self.base.normals.get(i).and_then(|n| n.get(k)).copied() {
                                let p = nrm.x * d.float_184 + d.float_188 * nrm.y;
                                let q = d.float_18c * nrm.z + p;
                                let x = n1.to_f32_lossy() * f32::midpoint(q, 1.0);
                                // Unsigned index, matching the 32-bit conditional move and integer-to-float conversion.
                                let idx = floor_magic(x).cast_unsigned();
                                let frac = x - idx.to_f32_lossy();
                                let c0 = c.get(idx as usize).or(c.last()).copied().unwrap_or(0.0);
                                match c.get(idx.wrapping_add(1) as usize) {
                                    Some(&next) if frac > 0.0 => c0 + frac * (next - c0),
                                    _ => c0,
                                }
                            } else {
                                c[0]
                            };
                            let bits = (val + 49152.0f32).to_bits().wrapping_add(0xb8c0_0000);
                            dst[o + 0xf] = bits.wrapping_sub(bits >> 8).trunc::<u8>();
                        }
                        k += 1;
                        if k >= src.count as usize {
                            break;
                        }
                    }
                }
            }
            i += 1;
            if i >= self.base.saved.len() {
                break;
            }
        }
    }
}

// Model-based particle effect. Its update, particle creation and destruction, hand-off to the chain system and destructor are covered separately.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use av_iface::{
    AnimInfo, BoundingBox, LightingManagerInterface, Material, Matrix3, ModelInstanceAnimatedInterface,
    ModelInstanceInterface, Transform, Vector3, VisualEffectInterface, VisualEffectParamType,
    VisualEffectTransitionType,
};

use crate::particle_system::BaseParticle;
use crate::particles_effect::{
    EffectsParticle, PARTICLES_EFFECT_RANDOM, ParticlesDrawContext, ParticlesEffectVirtuals,
};
use framework::cast::*;

/// Interface ID of the animated model-instance interface.
pub const IID_IS3D_MODEL_INSTANCE_ANIMATED: u32 = 0xa818_edd8;
/// Interface ID of the mesh-and-material interface.
pub const IID_IS3D_MESH_AND_MATERIAL: u32 = 0x26a6_8448;
/// Model key of SetModel(unsigned int): type 0x5ad0e817, group 0xbadb57f1
/// (`l104.f0 = 0xbadb57f15ad0e817`), `GetResource` IID 0x9ad0e7e3.
pub const MODEL_TYPE_ID: u32 = 0x5ad0_e817;
pub const MODEL_GROUP_ID: u32 = 0xbadb_57f1;
pub const IID_IS3D_MODEL: u32 = 0x9ad0_e7e3;
/// Factor applied to the particle size when rendering: 0.02.
const SIZE_SCALE: f64 = 0.02;
/// 2π (6.2831855f) and 1/2π (0.15915494f) of `ProcessModelParticle`.
const TWO_PI: f32 = 6.283_185_5;
const INV_TWO_PI: f32 = 0.159_154_94;

/// The trig functions are the `x86_64` libm versions (sincos, atan2, sin), emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::{atan2f as atan2f_x86, sincosf, sinf};

/// The index and fraction of a curve sampled at `x = (n - 1) * t`: the index is found with [`crate::brush_effect::floor_magic`] and the fraction is `x - (float)(unsigned)i`. With a fraction > 0 the value is interpolated with the next entry.
fn sample_curve(c: &[f32], x: f32) -> f32 {
    let i = floor_magic(x).cast_unsigned();
    let frac = x - i.to_f32_lossy();
    let Some(&v) = c.get(i as usize).or(c.last()) else { return 0.0 };
    match c.get(i as usize + 1) {
        Some(&next) if frac > 0.0 => v + frac * (next - v),
        _ => v,
    }
}

/// 3x3 matrix of the `Transform`, row by row.
fn rot9(t: &Transform) -> [f32; 9] {
    let r = &t.rot.rows;
    [r[0].x, r[0].y, r[0].z, r[1].x, r[1].y, r[1].z, r[2].x, r[2].y, r[2].z]
}

fn mat3(m: [f32; 9]) -> Matrix3 {
    Matrix3 {
        rows: [
            Vector3 { x: m[0], y: m[1], z: m[2] },
            Vector3 { x: m[3], y: m[4], z: m[5] },
            Vector3 { x: m[6], y: m[7], z: m[8] },
        ],
    }
}

/// What this effect uses of its base `ParticlesEffect`: the base methods it calls directly (not through the vtable) and the fields it reads and writes.
/// Every method takes `&self`. The base calls back into the derived effect through its vtable (Stop calls `DestroyParticle`, `SetVoidParams` calls `SetModel`, Shutdown calls Stop), so neither side holds a borrow across a call: the base keeps its data in cells and takes the list out and puts it back. Base methods that make those calls take the most derived effect as `this`, with no stored back-pointer.
pub trait ParticlesEffectBase: Sized {
    /// Base-class initialisation, given the derived effect as `this`.
    fn base_init(&self, this: &ModelBasedParticlesEffect<Self>) -> bool;
    /// Base-class shutdown, given the derived effect as `this`.
    fn base_shutdown(&self, this: &ModelBasedParticlesEffect<Self>);
    /// Base-class stop with the transition type.
    fn base_stop(&self, this: &ModelBasedParticlesEffect<Self>, t: VisualEffectTransitionType) -> bool;
    /// Base-class handling of void parameters.
    fn base_set_void_params(
        &self,
        this: &ModelBasedParticlesEffect<Self>,
        p: VisualEffectParamType,
        a: &[*mut c_void],
    ) -> bool;
    /// Base-class handling of setting the particle description.
    fn base_set_description(&self, this: &ModelBasedParticlesEffect<Self>, d: &Rc<FxParticlesDescription>);
    /// Init has already run.
    fn initialized(&self) -> bool;
    /// The integer that Stop tests (0 = stopped).
    fn f38(&self) -> i32;
    /// The description.
    fn description(&self) -> Option<Rc<FxParticlesDescription>>;
    /// The first `Transform` (the translation is the vortex's center).
    /// A copy: the real base keeps the data in a `RefCell`.
    fn transform_e4(&self) -> Transform;
    /// The second `Transform` (the base of `process_model_particle`).
    fn transform_11c(&self) -> Transform;
    /// A float, the time step.
    fn f160(&self) -> f32;
    /// A double, the tempo.
    fn f168(&self) -> f64;
    fn f194(&self) -> [f32; 3];
    /// The transition type of the Start of the child effects.
    fn f1e0(&self) -> VisualEffectTransitionType;
    /// The transition type of the Stop of the child effects.
    fn f1e4(&self) -> VisualEffectTransitionType;
    /// The box of the drawn particles (min xyz, max xyz).
    fn bounds(&self) -> [f32; 6];
    fn set_bounds(&self, b: [f32; 6]);
    fn f210(&self) -> [f32; 3];
    /// Alpha multiplier.
    fn f228(&self) -> f32;
    /// The global effect parameters (`FakePerspectiveParams`), read by `apply_fake_perspective`.
    fn global_params(&self) -> FakePerspectiveParams;
    /// The particle list (a list of particles, in order), taken out for a walk...
    fn take_particles(&self) -> Vec<Box<MBParticle>>;
    /// ...and put back; particles added meanwhile stay after them.
    fn put_particles(&self, l: Vec<Box<MBParticle>>);
    /// Adds a reference to the object. The derived effect does not override it.
    fn base_add_ref(&self) -> u32;
    /// Releases a reference to the object.
    fn base_release(&self, this: &ModelBasedParticlesEffect<Self>) -> u32;
}

/// The fields of the global effect parameters that `apply_fake_perspective` reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FakePerspectiveParams {
    pub scale_threshold: f32,
    pub scale_range: f32,
    pub collision_extent: f32,
    pub collision_push: f32,
    pub depth_scale: f32,
}

/// The view utilities fields (the draw context's view data) that `apply_fake_perspective` and the
/// active-particle rendering read: the camera position, the view direction, and the two screen axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FakePerspectiveView {
    pub camera_position: [f32; 3],
    pub view_direction: [f32; 3],
    pub screen_axis_1: [f32; 3],
    pub screen_axis_2: [f32; 3],
}

/// Model-based particle record, 0x60 bytes, allocated from a dedicated pool. It holds the [`EffectsParticle`] fields (age, life, position, velocity, size, spin, alpha, colour) followed by the attached effect, animation frame, roll and heading. Both classes share this record, so the base's list holds it.
pub type MBParticle = EffectsParticle;

/// What the effect reaches outside itself: `SL::spRM`'s models, the av_scene3d Material and
/// AnimInfo records, `SL::spLightingManager`.
mod sl {
    use super::*;
    /// Fetches the model resource for an instance id from the resource manager, using the key `{0x5ad0e817, 0xbadb57f1, id}` and requesting resource type 0x9ad0e7e3.
    pub(super) fn get_model_resource(instance: u32) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        let key =
            av_iface::PersistResourceKey { type_id: MODEL_TYPE_ID, group_id: MODEL_GROUP_ID, instance_id: instance };
        let rm = av_api::prelude::ctx().try_rm()?;
        av_api::sl::rm_get::<dyn av_iface::ResModelInterface>(&*rm, &key)
    }
    /// Gets model instance 0 from the resource as an animated instance (vtable slot 5).
    pub(super) fn create_model_instance(
        res: &dyn av_iface::ResModelInterface,
    ) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        let mut out = None;
        res.get_model_instance_animated(0, &mut out);
        out
    }
    /// Patches the av_scene3d material's flags. When asked, it also sets two of its byte fields to 1.
    pub(super) fn patch_material(mat: *mut Material, f: &mut dyn FnMut(u16) -> (u16, bool)) {
        // SAFETY: an interior pointer of the model instance's frame (MeshAndMaterialInterface::Material).
        let m = unsafe { &mut *mat };
        let (flags, ones) = f(m.flags);
        m.flags = flags;
        if ones {
            m.b9 = 1;
            m.ba = 1;
        }
    }
    /// Returns the global lighting manager, if one is registered.
    pub(super) fn lighting_manager() -> Option<Rc<dyn LightingManagerInterface>> {
        ctx().try_lighting_manager()
    }
    /// Converts the u16 at offset 2 of the av_scene3d animation info to f32; this is the rate.
    pub(super) fn anim_info_rate(info: *mut AnimInfo) -> f32 {
        // SAFETY: GetAnimInfo of a live av_scene3d model.
        f32::from(unsafe { ::av_scene3d::res_com::anim_info_of(info) }.frame_rate)
    }
}

/// Material flags chosen from the description's blend mode and bit 0x400 of its flags.
/// The bool says whether two of the material's byte fields become 1.
pub fn material_flags(f4: u16, desc_flags: u64, mode: u8) -> (u16, bool) {
    let flags = if (desc_flags >> 8).trunc::<u8>() & 4 == 0 { f4 | 8 } else { f4 & 0xfff7 };
    match mode {
        0 => (flags & 0xff7f, false),
        2 => (flags & 0xff7d, false),
        5 => ((flags & 0xff6f) | 0x10, true),
        6 => ((flags & 0xff6d) | 0x10, true),
        _ => (flags, false),
    }
}

/// Largest dimension of the model's bounding box, used by both `SetModel` variants. The box is read with `GetBounds` into a box that starts at min (1,1,1), max (0,0,0). Then `i = d.x > d.y ? 0 : 1`, and the result is `d[i] > d.z ? d[i] : d.z`.
fn model_extent(m: &dyn ModelInstanceInterface) -> f32 {
    let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
    m.get_bounds(&mut bb);
    let d = [bb.max.x - bb.min.x, bb.max.y - bb.min.y, bb.max.z - bb.min.z];
    let i = usize::from(d[0] <= d[1]);
    if d[i] > d[2] { d[i] } else { d[2] }
}

fn same_rc<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(y)),
        _ => false,
    }
}

/// Plain data of [`ModelBasedParticlesEffect`] (no handles).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModelParticlesState {
    /// Whether the processor's model was set successfully.
    pub processor_ready: bool,
    /// Whether the effect "<name>_slave" exists.
    pub has_slave_effect: bool,
    /// Whether the effect "<name>_death" exists.
    pub has_death_effect: bool,
    /// The largest dimension of the model.
    pub model_size: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ModelParticlesState>();
};

/// `ModelBasedParticlesEffect`. Unlike the original game, its own fields sit in cells and every
/// method takes `&self`, because the base calls the overrides back through `this` while the derived
/// method that called it is still running (Stop -> destroying a particle, `set_void_params` ->
/// `set_model`, Shutdown -> Stop); no borrow of a field is held across a call into the base or
/// another effect.
pub struct ModelBasedParticlesEffect<B: ParticlesEffectBase> {
    /// The underlying particles effect.
    pub base: B,
    /// The model instance, held with a reference.
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The same model, as its animated-instance interface, held by a reference count.
    pub animated: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The model processor (`EffectsModelProcessor`), which holds the description.
    pub processor: RefCell<EffectsModelProcessor>,
    /// Plain flags and sizes; never borrowed across a call into the base or another effect.
    pub st: RefCell<ModelParticlesState>,
    /// The pointer passed to `set_void_params` with parameter 13, if that parameter was set.
    pub void_param13: Cell<Option<*mut c_void>>,
    /// The chained system, held with a reference.
    pub chain: RefCell<Option<Rc<ModelBasedParticlesEffect<B>>>>,
}

impl<B: ParticlesEffectBase> ModelBasedParticlesEffect<B> {
    /// Builds the effect on top of the already-constructed base. It zeroes its own state (model, animated instance, chain system, model extent and the other flags) and creates the model processor.
    pub fn new(base: B) -> Self {
        Self {
            base,
            model: RefCell::new(None),
            animated: RefCell::new(None),
            processor: RefCell::new(EffectsModelProcessor { base: ModelProcessor::new(), description: None }),
            st: RefCell::new(ModelParticlesState::default()),
            void_param13: Cell::new(None),
            chain: RefCell::new(None),
        }
    }

    /// The model.
    pub fn model(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.model.borrow().clone()
    }

    /// The chained system.
    pub fn chain(&self) -> Option<Rc<ModelBasedParticlesEffect<B>>> {
        self.chain.borrow().clone()
    }

    /// Initialises the effect. Returns true if it is already initialised; otherwise runs the base init.
    pub fn init(&self) -> bool {
        if self.base.initialized() {
            return true;
        }
        self.base.base_init(self)
    }

    /// Shuts the effect down. Only valid after Init. It clears and releases the model and the animated instance, then runs the base shutdown.
    pub fn shutdown(&self) {
        if !self.base.initialized() {
            return;
        }
        let m = self.model.borrow_mut().take();
        drop(m);
        let a = self.animated.borrow_mut().take();
        drop(a);
        self.base.base_shutdown(self);
    }

    /// Stops the effect. If there is a chained system and the base's field at 0x38 is zero, the chained system is stopped with the same transition type. Then the base stop runs.
    pub fn stop(&self, t: VisualEffectTransitionType) -> bool {
        if let Some(c) = self.chain()
            && self.base.f38() == 0
        {
            c.stop(t);
        }
        self.base.base_stop(self, t)
    }

    /// Parameter 13 stores the first pointer and sets a flag; other parameters go to the base.
    /// An empty list stores a null pointer.
    pub fn set_void_params(&self, p: VisualEffectParamType, a: &[*mut c_void]) -> bool {
        if p.0 == 13 {
            self.void_param13.set(Some(a.first().copied().unwrap_or(std::ptr::null_mut())));
            return true;
        }
        self.base.base_set_void_params(self, p, a)
    }

    /// Sets the chained system. Does nothing if it is the same one. Otherwise it adds a reference to the new one when present, stores it, and releases the old one when present. The `Rc` holds the memory instead of the base's intrusive count.
    pub fn set_chain_system(&self, c: Option<Rc<ModelBasedParticlesEffect<B>>>) {
        if same_rc(self.chain.borrow().as_ref(), c.as_ref()) {
            return;
        }
        if let Some(n) = &c {
            n.base.base_add_ref();
        }
        let old = self.chain.replace(c);
        if let Some(o) = old {
            o.base.base_release(&o);
        }
    }

    /// Sets the model. The stored model is replaced only when it changed. Also stores the model's animated-instance interface (queried by IID) and the largest dimension of its bounding box.
    /// Unlike the original game, a null model panics, since the bounding box is read from it.
    // The model is handed over by value like every other setter of this effect.
    #[allow(clippy::needless_pass_by_value, reason = "the cell stores the option; 34 callers pass an owned option")]
    pub fn set_model(&self, m: Option<Rc<dyn ModelInstanceInterface>>) {
        if !same_rc(self.model.borrow().as_ref(), m.as_ref()) {
            let old = self.model.replace(m.clone());
            drop(old);
        }
        let anim = m.as_ref().and_then(|m| m.as_animated());
        let old = self.animated.replace(anim);
        drop(old);
        let model = self.model().expect("SetModel: GetBounds on a null model");
        self.st.borrow_mut().model_size = model_extent(&*model);
    }

    /// Sets the model by resource id. An id of 0 does nothing. Otherwise it looks up the model resource, drops the previous animated instance, creates a new instance and keeps it as the model. It sets the play mode to 3, stores the largest dimension and patches the material flags.
    pub fn set_model_id(&self, id: u32) {
        if id == 0 {
            return;
        }
        let Some(res) = sl::get_model_resource(id) else { return };
        let old = self.animated.borrow_mut().take();
        drop(old);
        let anim = sl::create_model_instance(&*res);
        *self.animated.borrow_mut() = anim.clone();
        let mi = anim.as_ref().and_then(|a| a.as_model_instance());
        if !same_rc(self.model.borrow().as_ref(), mi.as_ref()) {
            let old = self.model.replace(mi);
            drop(old);
        }
        anim.as_ref().expect("SetModel: CreateInstance gave null").set_play_mode(3);
        let model = self.model().expect("SetModel: GetBounds on a null model");
        self.st.borrow_mut().model_size = model_extent(&*model);
        let Some(mm) = model.as_mesh_and_material() else {
            return;
        };
        if mm.mesh_count() != 0 {
            let mut i = 0u32;
            while i < mm.mesh_count().cast_unsigned() {
                let mat = mm.material_mut(i);
                let d = self.base.description().expect("SetModel: no description");
                let (flags, mode) = (d.base.qword_10, d.base.byte_12c);
                sl::patch_material(mat, &mut |f4| material_flags(f4, flags, mode));
                i += 1;
            }
        }
    }

    /// Sets the particle description. Does nothing without bit 0 of the description's flags.
    /// Otherwise the base keeps the description. The model, animated instance and chain system are released,
    /// the size becomes 1.0, the processor loses its model, and `processor_ready` and `void_param13` are
    /// cleared.
    /// If the description names a model (its model id is outside {0, -1}, or its model list is non-empty),
    /// the model is set from an id drawn at random from the list, or from the description's id.
    /// With a model: bit 0 of the flags sets draw attributes {4, 1, 1, 1, 1}. Bit 8 of the flags (the description
    /// goes to the processor) or bit 2 makes the processor take the model in format 10 and sort its meshes by
    /// direction (0, 0, -1).
    /// Last, two flags record whether effects named "<name>_slave" and "<name>_death" exist in the effects manager.
    pub fn set_description(&self, d: &Rc<FxParticlesDescription>) {
        if d.base.qword_10 & 1 == 0 {
            return;
        }
        self.base.base_set_description(self, d);
        let m = self.model.borrow_mut().take();
        drop(m);
        let a = self.animated.borrow_mut().take();
        drop(a);
        self.st.borrow_mut().model_size = 1.0;
        let c = self.chain.borrow_mut().take();
        drop(c);
        self.processor.borrow_mut().base.set_model(None);
        self.st.borrow_mut().processor_ready = false;
        self.void_param13.set(None);
        if d.base.dword_128.wrapping_add(1) >= 2 || !d.base.dwords_280.is_empty() {
            if d.base.dwords_280.is_empty() {
                self.set_model_id(d.base.dword_128);
            } else {
                let i = PARTICLES_EFFECT_RANDOM
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .random_uint32_uniform(d.base.dwords_280.len().trunc::<u32>());
                if let Some(&id) = d.base.dwords_280.get(i as usize) {
                    self.set_model_id(id);
                }
            }
            if let Some(m) = self.model() {
                let desc = self.base.description().expect("SetDescription: no description");
                if desc.base.qword_0 & 1 != 0 {
                    let one = 1.0f32.to_bits();
                    let mut attrs: [u32; 5] = [4, one, one, one, one];
                    m.set_draw_attributes(&mut attrs);
                }
                let to_processor = (desc.base.qword_10 >> 8) & 1 != 0;
                let mut pr = self.processor.borrow_mut();
                if to_processor {
                    pr.description = Some(desc.clone());
                }
                if to_processor || desc.base.qword_10 & 4 != 0 {
                    pr.base.set_dest_format(10);
                    let ok = pr.base.set_model(Some(&m));
                    self.st.borrow_mut().processor_ready = ok;
                    if ok {
                        processor_sort_meshes(&mut pr.base, &[0.0, 0.0, -1.0]);
                    }
                }
            }
        }
        let desc = self.base.description().expect("SetDescription: no description");
        let name = String::from_utf8_lossy(&desc.base.string_1d0).into_owned();
        let em = ctx().try_effects_manager().expect("SL::spEffectsManager");
        self.st.borrow_mut().has_slave_effect = em.has_visual_effect(&format!("{name}_slave"));
        let em = ctx().try_effects_manager().expect("SL::spEffectsManager");
        self.st.borrow_mut().has_death_effect = em.has_visual_effect(&format!("{name}_death"));
    }
}

/// Sorts the processor's meshes along a direction (the av_scene3d sort).
fn processor_sort_meshes(p: &mut ModelProcessor, dir: &[f32; 3]) {
    p.sort_meshes(dir);
}

/// Grows the base's bounding box (min and max corners) to include a point. An empty box (min.x > max.x) becomes the point. Otherwise each component is extended with `max = max > v ? max : v` and `min = min < v ? min : v`.
fn extend_box<B: ParticlesEffectBase>(base: &B, x: f32, y: f32, z: f32) {
    let mut b = base.bounds();
    if b[0] > b[3] {
        b = [x, y, z, x, y, z];
    } else {
        b[3] = if b[3] > x { b[3] } else { x };
        b[0] = if b[0] < x { b[0] } else { x };
        b[4] = if b[4] > y { b[4] } else { y };
        b[1] = if b[1] < y { b[1] } else { y };
        b[5] = if b[5] > z { b[5] } else { z };
        b[2] = if b[2] < z { b[2] } else { z };
    }
    base.set_bounds(b);
}

/// Grows a non-empty box by `k` on every side. Callers compute `k` as the model extent times the first curve value times 0.02.
fn grow_box<B: ParticlesEffectBase>(base: &B, k: f32) {
    let mut b = base.bounds();
    if !(b[0] > b[3]) {
        b[0] -= k;
        b[1] -= k;
        b[2] -= k;
        b[3] += k;
        b[4] += k;
        b[5] += k;
        base.set_bounds(b);
    }
}

impl<B: ParticlesEffectBase> ModelBasedParticlesEffect<B> {
    /// Applies the fake-perspective correction to a particle, computed in single precision. The depth is the
    /// dot product of the position with the view vector plus an offset, and the scale becomes `(gp.f40 / depth) * scale`.
    /// When `t = (scale - gp.f30) / gp.f34 > 0`, the position moves by `((axis * (scale - 1)) * min(1, t)) * proj`
    /// on the two screen axes, where `proj` is the product of `pos - camera` with each axis.
    /// When `|scale| > depth`: if depth > 0, the particle is heading toward the camera (velocity . view < 0) and
    /// both projections lie within gp.f38. Then its velocity reflects in the view vector and gains `gp.f3c * proj`
    /// on both axes, a "`camera_collision`" effect starts at the position, and the function returns 1. Otherwise the
    /// attached effect, if running, is stopped and released, and the function returns 0.
    /// Outside that case it returns 1.
    pub fn apply_fake_perspective(
        &self,
        off: f32,
        vu: &FakePerspectiveView,
        p: &mut MBParticle,
        pos: &mut Vector3,
        scale: &mut f32,
    ) -> bool {
        let gp = self.base.global_params();
        let depth =
            ((pos.x * vu.view_direction[0] + vu.view_direction[1] * pos.y) + vu.view_direction[2] * pos.z) + off;
        let s = (gp.depth_scale / depth) * *scale;
        *scale = s;
        let (x, y, z) = (pos.x, pos.y, pos.z);
        let (dx, dy, dz) = (x - vu.camera_position[0], y - vu.camera_position[1], z - vu.camera_position[2]);
        let right = (dx * vu.screen_axis_1[0] + dy * vu.screen_axis_1[1]) + dz * vu.screen_axis_1[2];
        let up = (dx * vu.screen_axis_2[0] + dy * vu.screen_axis_2[1]) + dz * vu.screen_axis_2[2];
        let t = (s - gp.scale_threshold) / gp.scale_range;
        if t > 0.0 {
            let m = if 1.0 < t { 1.0 } else { t };
            let k = s + -1.0;
            let x1 = x + ((vu.screen_axis_1[0] * k) * m) * right;
            let y1 = y + ((vu.screen_axis_1[1] * k) * m) * right;
            let z1 = z + ((k * vu.screen_axis_1[2]) * m) * right;
            let k2 = -1.0 + *scale;
            pos.x = ((vu.screen_axis_2[0] * k2) * m) * up + x1;
            pos.y = ((vu.screen_axis_2[1] * k2) * m) * up + y1;
            pos.z = ((k2 * vu.screen_axis_2[2]) * m) * up + z1;
        }
        if !(scale.abs() > depth) {
            return true;
        }
        if depth > 0.0 {
            let v = p.velocity();
            let dot = (v.x * vu.view_direction[0] + v.y * vu.view_direction[1]) + v.z * vu.view_direction[2];
            if dot < 0.0 && gp.collision_extent > right.abs() && gp.collision_extent > up.abs() {
                let d2 = dot + dot;
                let rx = v.x - vu.view_direction[0] * d2;
                let ry = v.y - vu.view_direction[1] * d2;
                let rz = v.z - vu.view_direction[2] * d2;
                let k = gp.collision_push;
                let ax = ((vu.screen_axis_1[0] * k) * right) + rx;
                let ay = ((vu.screen_axis_1[1] * k) * right) + ry;
                let az = ((k * vu.screen_axis_1[2]) * right) + rz;
                let k = gp.collision_push;
                p.set_velocity(Vector3 {
                    x: ((vu.screen_axis_2[0] * k) * up) + ax,
                    y: ((vu.screen_axis_2[1] * k) * up) + ay,
                    z: ((k * vu.screen_axis_2[2]) * up) + az,
                });
                let mut fx: Option<Rc<dyn VisualEffectInterface>> = None;
                let em = ctx().try_effects_manager().expect("SL::spEffectsManager");
                if em.create_visual_effect_by_name("camera_collision", &mut fx) {
                    let fx = fx.as_ref().expect("CreateVisualEffect returned 1 without effect");
                    let tr = Transform {
                        generation: 1,
                        flags: 1,
                        rot: mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
                        trans_scale: [pos.x, pos.y, pos.z, 1.0],
                    };
                    fx.set_source_transform(&tr);
                    fx.start(self.base.f1e0());
                }
                return true;
            }
        }
        let Some(fx) = p.visual_effect.clone() else { return false };
        if !fx.is_started() {
            return false;
        }
        fx.stop(self.base.f1e4());
        p.visual_effect = None;
        false
    }

    /// Builds the particle's local transform. The scale is `scale`. In alignment modes 2, 3 and 4 it aligns to the
    /// normalized velocity, with the damped heading and roll. In the other modes the spin turns it. Then the spin
    /// `f30` times the curve (age) turns it, and the wiggles move the position.
    /// The transform is multiplied into the second transform (`transform_11c`) and the result is written to `out`.
    /// The box is extended with the translation.
    pub fn process_model_particle(
        &self,
        p: &mut MBParticle,
        age: f32,
        scale: f32,
        pos: &mut Vector3,
        out: &mut Transform,
    ) {
        let desc = self.base.description().expect("ProcessModelParticle: no description");
        let d = &desc.base;
        // l112: identity, scale `scale`; bit 1 of the flags is set when scale is not 1.
        let f1_0: u8 = if scale == 1.0 { 0 } else { 2 };
        let mut r = [1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let mut f1: u8 = f1_0;
        let f0: u8;
        let mode = d.byte_12d;
        // columns 0 and 2 (v103/v104/v72, v70/v71/v73) after the first block.
        let (c0, c2): ([f32; 3], [f32; 3]);
        if mode.wrapping_sub(2) <= 2 {
            let v = p.velocity();
            let mut dir = [v.x, v.y, v.z];
            let len = (v.z * v.z + (v.y * v.y + v.x * v.x)).sqrt();
            if len > 0.0 {
                let inv = 1.0 / len;
                dir = [v.x * inv, v.y * inv, inv * v.z];
            }
            let m = match mode {
                2 => ::av_scene3d::utilities::align_x_to_dir_with_y_up(&dir),
                4 => ::av_scene3d::utilities::align_z_to_dir_with_y_up(&dir),
                3 => ::av_scene3d::utilities::align_y_to_dir(&dir),
                _ => [0.0; 9],
            };
            // M * R (R identity), each term `(m[i0]*r[0j] + m[i1]*r[1j]) + m[i2]*r[2j]`.
            let mut n = [0.0f32; 9];
            for i in 0..3 {
                for j in 0..3 {
                    n[i * 3 + j] = (m[i * 3] * r[j] + m[i * 3 + 1] * r[3 + j]) + m[i * 3 + 2] * r[6 + j];
                }
            }
            r = n;
            f1 |= 4;
            let mut cnt: u8 = 2;
            let spin = d.float_214;
            if spin > 0.0 {
                let h = atan2f_x86(-m[6], m[0]) * INV_TWO_PI;
                let mut prev = p.heading;
                let target = if prev == -999.0 {
                    h
                } else {
                    if -0.5 + f64::from(prev) > f64::from(h) {
                        prev += -1.0;
                    } else if f64::from(h) > f64::from(prev) + 0.5 {
                        prev += 1.0;
                    }
                    0.066_666_67 / spin * (h - prev) + prev
                };
                let (s, c) = sincosf((target - h) * TWO_PI);
                let (r0, r3, r6, r2, r5, r8) = (r[0], r[3], r[6], r[2], r[5], r[8]);
                r[0] = r0 * c - r2 * s;
                r[3] = r3 * c - r5 * s;
                r[6] = c * r6 - s * r8;
                r[2] = r2 * c + r0 * s;
                r[5] = r5 * c + r3 * s;
                r[8] = c * r8 + s * r6;
                cnt = 3;
                p.heading = target;
            }
            let roll = d.float_218;
            if roll != 0.0 {
                let nz = -dir[2];
                let (axis_y, axis_x) = if (d.qword_10.cast_signed()) < 0 {
                    let k = d.float_144;
                    let f210 = self.base.f210();
                    let a = f210[0] * k;
                    let b = f210[1] * k;
                    (0.0 * b + a * nz, k * f210[2])
                } else {
                    let f194 = self.base.f194();
                    (nz * f194[0] + 0.0 * f194[1], f194[2])
                };
                let axis_z = roll * (dir[0] * axis_x + axis_y);
                let dt = self.base.f160();
                let norm = p.roll - p.roll * d.float_21c * dt;
                p.roll = norm;
                let lerp_t = axis_z * dt + norm;
                p.roll = lerp_t;
                let (s, c) = sincosf(lerp_t);
                let (r0, r1, r3, r4, r6, r7) = (r[0], r[1], r[3], r[4], r[6], r[7]);
                r[0] = s * r1 + c * r0;
                r[3] = s * r4 + c * r3;
                r[6] = s * r7 + c * r6;
                r[1] = r1 * c - r0 * s;
                r[4] = r4 * c - r3 * s;
                r[7] = c * r7 - r6 * s;
                cnt += 1;
            }
            f0 = cnt;
            c0 = [r[0], r[3], r[6]];
            c2 = [r[2], r[5], r[8]];
        } else {
            let (s, c) = sincosf(p.heading * TWO_PI);
            let scale_x = c * 0.0;
            let scale_y = 0.0 * s;
            r[0] = c - scale_y;
            r[3] = scale_x - scale_y;
            r[6] = scale_x - s;
            r[2] = s + scale_x;
            r[5] = scale_x + scale_y;
            r[8] = scale_y + c;
            f1 = f1_0 | 4;
            f0 = 2;
            c0 = [r[0], r[3], r[6]];
            c2 = [r[2], r[5], r[8]];
        }
        // spin by the curve.
        let n = d.floats_110.len().trunc::<u32>();
        let k = if n == 1 {
            d.floats_110.first().copied().unwrap_or(0.0)
        } else {
            sample_curve(&d.floats_110, n.wrapping_sub(1).to_f32_lossy() * age)
        };
        let (s, c) = sincosf(p.spin() * k * TWO_PI);
        r[0] = c * c0[0] - s * c2[0];
        r[3] = c * c0[1] - s * c2[1];
        r[6] = c * c0[2] - s * c2[2];
        r[2] = c2[0] * c + c0[0] * s;
        r[5] = c2[1] * c + c0[1] * s;
        r[8] = c * c2[2] + c0[2] * s;
        // wiggles: the argument uses the input position; writes after each one.
        if !d.wiggles.is_empty() && (d.qword_10 >> 8) & 1 == 0 {
            let t = self.base.f168().to_f32_lossy();
            let (x0, y0, z0) = (pos.x, pos.y, pos.z);
            let (mut x, mut y, mut z) = (x0, y0, z0);
            for w in &d.wiggles {
                let sn = sinf(((w.vector_4.x * x0 + w.vector_4.y * y0) + w.vector_4.z * z0) + w.value_0 * t);
                x += w.vector_10.x * sn;
                y += w.vector_10.y * sn;
                z += sn * w.vector_10.z;
                *pos = Vector3 { x, y, z };
            }
        }
        let local = Transform {
            generation: f0.wrapping_add(2),
            flags: f1 | 5,
            rot: mat3(r),
            trans_scale: [pos.x, pos.y, pos.z, scale],
        };
        let t11c = self.base.transform_11c();
        let mut world =
            Transform { generation: 0, flags: t11c.flags, rot: mat3(rot9(&t11c)), trans_scale: t11c.trans_scale };
        world.mul_assign(&local);
        out.assign(&world);
        let [tx, ty, tz, _] = out.trans_scale;
        extend_box(&self.base, tx, ty, tz);
    }
}

impl<B: ParticlesEffectBase> ModelBasedParticlesEffect<B> {
    /// Renders the active particles. Zeroes the bounding box (min 1, max 0) and sets part of the
    /// draw attributes: with no model, {0, 1, 1, 1, 1}; bit 0 of the flags sets bit 2.
    /// For each particle: the position (twisted around the centre by its height when the twist
    /// flag is set), age = f4 / f8, and size = f28 * 0.02 * the size curve. With bit 1 of the
    /// flags, fake perspective is applied first, and a result of 0 skips the particle.
    /// The transform comes from `process_model_particle`. The colour and alpha come from curves.
    /// With a model: it sets the transform and the alpha in the attributes (bit 1: transparent).
    /// Then it sets the animation frame (`animated`), or without one, applies light (bit 2) and
    /// deformation (bit 8) through the processor. Then it sets the draw attributes and draws.
    /// The attached effect, if running, gets the alpha (bit 4: SetFloatParams(3)) and the
    /// transform (bit 3: translation only, via the effect transform; otherwise via the source
    /// transform).
    /// Then shading is reset. If the box is not empty, it grows by the model extent times curve[0]
    /// times 0.02 on each side.
    pub fn render_active_particles(&self, ctx: &dyn ParticlesDrawContext) {
        self.base.set_bounds([1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        let one = 1.0f32.to_bits();
        // l88: the first u16 is zeroed; the bytes after it are left with stack garbage in the original
        // Unlike the original game, they are zeroed here.
        let mut attrs: [u32; 5] = [0, one, one, one, one];
        let desc = self.base.description().expect("RenderActiveParticles: no description");
        if let Some(m) = self.model() {
            let a = m.get_draw_attributes();
            attrs = a;
            if desc.base.qword_0 & 1 != 0 {
                attrs[0] = (attrs[0] & !0xff) | u32::from((a[0].trunc::<u8>()) | 4);
            }
        }
        let mut list = self.base.take_particles();
        if !list.is_empty() {
            let ncol = desc.base.vectors_b0.len().trunc::<u32>();
            let ncol_f = ncol.wrapping_sub(1).to_f32_lossy();
            let vu = ctx.model_view();
            let gp = self.base.global_params();
            let off = ((vu.camera_position[1] / vu.view_direction[1])
                - ((vu.view_direction[1] * vu.camera_position[1] + vu.view_direction[0] * vu.camera_position[0])
                    + vu.view_direction[2] * vu.camera_position[2]))
                + gp.depth_scale;
            for p in &mut list {
                let p: &mut MBParticle = p;
                let desc = self.base.description().expect("RenderActiveParticles: no description");
                let d = &desc.base;
                let mut pos = p.base.position_c;
                if d.float_15c != 0.0 {
                    let t = self.base.transform_e4().trans_scale;
                    let (x, y, z) = (pos.x, pos.y, pos.z);
                    let dx = x - t[0];
                    let dy = y - t[1];
                    let dz = z - t[2];
                    let (s, c) = sincosf(d.float_15c * dy);
                    pos.x = (dx * c - dz * s) + x;
                    pos.z = (dx * s + dz * c) + z;
                }
                let age = p.age() / p.life();
                let size_k = f64::from(p.size()) * SIZE_SCALE;
                let n = (d.floats_e0.len().trunc::<u32>()).wrapping_sub(1);
                let sz = if n == 0 {
                    d.floats_e0.first().copied().unwrap_or(0.0)
                } else {
                    sample_curve(&d.floats_e0, n.to_f32_lossy() * age)
                };
                let mut size = (size_k * f64::from(sz)).to_f32_lossy();
                if d.qword_10 & 2 != 0 {
                    let mut fs = size;
                    if !self.apply_fake_perspective(off, &vu, p, &mut pos, &mut fs) {
                        continue;
                    }
                    size = fs;
                }
                // l216: identity rotation, scale 1, first field 0; the translation stays for
                // ProcessModelParticle.
                let mut tr = Transform {
                    generation: 0,
                    flags: 0,
                    rot: mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
                    trans_scale: [0.0, 0.0, 0.0, 1.0],
                };
                self.process_model_particle(p, age, size, &mut pos, &mut tr);
                let desc = self.base.description().expect("RenderActiveParticles: no description");
                let d = &desc.base;
                let col = if ncol == 1 {
                    [d.vectors_b0[0].x, d.vectors_b0[0].y, d.vectors_b0[0].z]
                } else {
                    let x = age * ncol_f;
                    let i = floor_magic(x).cast_unsigned();
                    let frac = x - i.to_f32_lossy();
                    let (a, b) = (
                        d.vectors_b0[i as usize],
                        if frac > 0.0 { d.vectors_b0[i as usize + 1] } else { d.vectors_b0[i as usize] },
                    );
                    if frac > 0.0 {
                        let w = 1.0 - frac;
                        [b.x * frac + a.x * w, b.y * frac + a.y * w, frac * b.z + w * a.z]
                    } else {
                        [a.x, a.y, a.z]
                    }
                };
                let pc = p.colour();
                let r = col[0] * pc[0];
                let g = col[1] * pc[1];
                let b = col[2] * pc[2];
                let na = (d.floats_c8.len().trunc::<u32>()).wrapping_sub(1);
                let a_curve = if na == 0 {
                    d.floats_c8.first().copied().unwrap_or(0.0)
                } else {
                    sample_curve(&d.floats_c8, age * na.to_f32_lossy())
                };
                let alpha = p.alpha() * a_curve * self.base.f228();
                if let Some(model) = self.model() {
                    model.set_transform(&tr);
                    attrs[4] = alpha.to_bits();
                    let mut flags = attrs[0].trunc::<u8>();
                    flags = if alpha == 1.0 {
                        if d.floats_c8.len() >= 2 { flags | 2 } else { flags & 0xfd }
                    } else {
                        flags | 2
                    };
                    attrs[0] = (attrs[0] & !0xff) | u32::from(flags);
                    let animated = self.animated.borrow().clone().filter(|a| a.get_frame_count() >= 2);
                    if let Some(anim) = animated {
                        let dt = self.base.f160();
                        let k = d.float_27c;
                        let frame_idx = if 0.0 < k { dt * k } else { dt };
                        let rate = if d.qword_10 & 0x40 == 0 {
                            1000.0 / sl::anim_info_rate(anim.get_anim_info())
                        } else {
                            let v = p.velocity();
                            (v.z * v.z + (v.x * v.x + v.y * v.y)).sqrt()
                        };
                        p.anim_frame += frame_idx * rate;
                        let count = anim.get_frame_count();
                        let total = count.to_f32_lossy();
                        if d.qword_10 & 0x20 != 0 && p.anim_frame >= total {
                            anim.set_frame(count - 1);
                        } else {
                            let mut fr = p.anim_frame;
                            if fr >= total {
                                let q = floor_magic(fr / total);
                                fr -= count.wrapping_mul(q).to_f32_lossy();
                                p.anim_frame = fr;
                            }
                            anim.set_frame(floor_magic(fr));
                        }
                    } else if self.st.borrow().processor_ready {
                        if d.qword_10 & 4 != 0 {
                            let lm = sl::lighting_manager().expect("SL::spLightingManager");
                            self.processor.borrow_mut().base.light_model(&*lm, false);
                        }
                        if (d.qword_10 >> 8) & 1 != 0 {
                            let t = self.base.f168().to_f32_lossy();
                            self.processor.borrow_mut().deform_model(t);
                        }
                    }
                    attrs[1] = r.to_bits();
                    attrs[2] = g.to_bits();
                    attrs[3] = b.to_bits();
                    model.set_draw_attributes(&mut attrs);
                    model.draw(ctx.draw_context(), false);
                }
                if let Some(fx) = p.visual_effect.clone()
                    && fx.is_started()
                {
                    if d.qword_10 & 0x10 != 0 {
                        fx.set_float_params(VisualEffectParamType(3), &[alpha]);
                    }
                    if d.qword_10 & 8 == 0 {
                        fx.set_source_transform(&tr);
                    } else {
                        let t2 = Transform {
                            generation: 1,
                            flags: 1,
                            rot: mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
                            trans_scale: [tr.trans_scale[0], tr.trans_scale[1], tr.trans_scale[2], 1.0],
                        };
                        fx.set_effect_transform(&t2);
                    }
                }
            }
        }
        self.base.put_particles(list);
        ctx.reset_shade();
        let k = (f64::from(self.st.borrow().model_size * desc.base.floats_e0[0]) * SIZE_SCALE).to_f32_lossy();
        grow_box(&self.base, k);
    }
}

// Covers `UpdateActiveParticles`, `CreateParticle`, `HandOffParticleToChainSystem`, `DestroyParticle` and the destructor.

/// What the R-O1-02b uses beyond the base (R-O0-05a/R-O0-05d): the particles-effect methods called
/// without virtual dispatch, the virtual methods that the class does not override, and the
/// particle simulator base. Whoever wires the base implements them together with
/// [`ParticlesEffectBase`].
pub trait ParticlesEffectChainBase: ParticlesEffectBase {
    /// Initialises the first 0x44 bytes of the particle.
    fn init_effects_particle(&self, p: &mut MBParticle);
    /// Advances the random-walk motion by the given time step.
    fn update_random_walk(&self, dt: f32);
    /// Returns whether the effect has started.
    fn is_started(&self) -> bool;
    /// Starts the effect with the given transition type.
    fn start(&self, this: &ModelBasedParticlesEffect<Self>, t: VisualEffectTransitionType);
    /// Whether the particle simulator is in a delayed stop.
    fn is_in_delayed_stop(&self) -> bool;
    /// The random walk clock.
    fn set_f1a0(&self, v: f32);
    /// The random walk velocity.
    fn set_f1a8(&self, v: [f32; 3]);
    /// Appends the particle to the simulator's list and updates the two counters.
    fn add_particle(&self, p: Box<MBParticle>);
}

/// Identity transform for local variables: values {1, 0, 0, 0}, scale 1.0, and the first two bytes zeroed.
fn identity_transform() -> Transform {
    Transform {
        generation: 0,
        flags: 0,
        rot: mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

/// The translation-only transform (first field 0x0101, identity rotation, scale 1.0) that
/// `UpdateActiveParticles` and `DestroyParticle` build.
fn translation_transform(t: [f32; 3]) -> Transform {
    Transform {
        generation: 1,
        flags: 1,
        rot: mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        trans_scale: [t[0], t[1], t[2], 1.0],
    }
}

impl<B: ParticlesEffectChainBase> ModelBasedParticlesEffect<B> {
    /// Runs `f` on the chained system, which may be this effect itself.
    fn with_chain<R>(&self, f: impl FnOnce(&Self) -> R) -> Option<R> {
        let c = self.chain()?;
        Some(f(&c))
    }

    /// Resets the active-particle bounding box to min (1,1,1) and max (0,0,0), so it is empty.
    /// For each particle, if the attached effect is running, the age is the particle's age divided by its lifetime and the size is the stored size times 0.02 times the size curve. `ProcessModelParticle` then extends the box.
    /// If the effect is running, the alpha is set (scaled by the alpha curve and a stored factor) through `SetFloatParams(3)` when the alpha flag is set. The transform is passed with only its translation through `SetEffectTransform` when the translation flag is set, and otherwise through `SetSourceTransform`.
    /// Without a running effect, the position is transformed by the transform matrix (per row, `((m0*x + m1*y) + m2*z) * scale + t`) and the box is extended.
    /// If the box is not empty, it grows on each side by the stored growth value times the first curve value times 0.02.
    pub fn update_active_particles(&self) {
        self.base.set_bounds([1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        let mut list = self.base.take_particles();
        if list.is_empty() {
            self.base.put_particles(list);
            return;
        }
        for p in &mut list {
            let p: &mut MBParticle = p;
            let started = match &p.visual_effect {
                Some(fx) => fx.is_started(),
                None => false,
            };
            if started {
                let desc = self.base.description().expect("UpdateActiveParticles: no description");
                let d = &desc.base;
                let mut pos = p.base.position_c;
                let age = p.age() / p.life();
                let size_k = f64::from(p.size()) * SIZE_SCALE;
                let n = (d.floats_e0.len().trunc::<u32>()).wrapping_sub(1);
                let sz = if n == 0 {
                    d.floats_e0.first().copied().unwrap_or(0.0)
                } else {
                    sample_curve(&d.floats_e0, n.to_f32_lossy() * age)
                };
                let size = (size_k * f64::from(sz)).to_f32_lossy();
                let mut tr = identity_transform();
                self.process_model_particle(p, age, size, &mut pos, &mut tr);
                let fx = p.visual_effect.clone().expect("UpdateActiveParticles: particle has no visual effect");
                let desc = self.base.description().expect("UpdateActiveParticles: no description");
                let d = &desc.base;
                if d.qword_10 & 0x10 != 0 {
                    let na = (d.floats_c8.len().trunc::<u32>()).wrapping_sub(1);
                    let a_curve = if na == 0 {
                        d.floats_c8.first().copied().unwrap_or(0.0)
                    } else {
                        sample_curve(&d.floats_c8, age * na.to_f32_lossy())
                    };
                    let alpha = p.alpha() * a_curve * self.base.f228();
                    fx.set_float_params(VisualEffectParamType(3), &[alpha]);
                }
                // the original rereads the flags byte after the SetFloatParams.
                let desc = self.base.description().expect("UpdateActiveParticles: no description");
                if desc.base.qword_10 & 8 == 0 {
                    fx.set_source_transform(&tr);
                } else {
                    fx.set_effect_transform(&translation_transform([
                        tr.trans_scale[0],
                        tr.trans_scale[1],
                        tr.trans_scale[2],
                    ]));
                }
            } else {
                let t = self.base.transform_11c();
                let m = rot9(&t);
                let [tx, ty, tz, s] = t.trans_scale;
                let (x, y, z) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
                let wx = ((m[0] * x + m[1] * y) + m[2] * z) * s + tx;
                let wy = ((m[3] * x + m[4] * y) + m[5] * z) * s + ty;
                let wz = ((m[6] * x + m[7] * y) + m[8] * z) * s + tz;
                extend_box(&self.base, wx, wy, wz);
            }
        }
        self.base.put_particles(list);
        let b = self.base.bounds();
        if !(b[0] > b[3]) {
            let desc = self.base.description().expect("UpdateActiveParticles: no description");
            let k = (f64::from(self.st.borrow().model_size * desc.base.floats_e0[0]) * SIZE_SCALE).to_f32_lossy();
            grow_box(&self.base, k);
        }
    }

    /// Creates a particle: its record is zeroed, including the particle, velocity and colour fields, and then initialised with `InitEffectsParticle`.
    /// For a live particle, the two fields at 0x50 and 0x54 are zeroed. The heading is -999 in modes 2 to 4 of the mode field; otherwise it is `atan2f(-m20, m00) * (1/2π)` from the transform.
    /// If the description has a name, the effect `<name>_slave` is created. If that succeeds, `SetVoidParams(13)` is called with the stored parameters when their flag is set, and the effect is started with the stored transition.
    /// Some fields (0x28 to 0x38 and 0x44) are zeroed here, where they would otherwise stay unset until `InitEffectsParticle` writes them.
    pub fn create_particle(&self) -> Box<MBParticle> {
        let mut p = Box::new(MBParticle { base: BaseParticle::new(), ..Default::default() });
        self.base.init_effects_particle(&mut p);
        if p.base.alive == 0 {
            return p;
        }
        p.anim_frame = 0.0;
        p.roll = 0.0;
        let desc = self.base.description().expect("CreateParticle: no description");
        p.heading = if desc.base.byte_12d.wrapping_sub(2) < 3 {
            -999.0
        } else {
            let r = &self.base.transform_e4().rot.rows;
            atan2f_x86(-r[2].x, r[0].x) * INV_TWO_PI
        };
        if desc.base.string_1d0.is_empty() {
            return p;
        }
        let em = ctx().try_effects_manager().expect("SL::spEffectsManager");
        let name = format!("{}_slave", String::from_utf8_lossy(&desc.base.string_1d0));
        drop(p.visual_effect.take());
        if em.create_visual_effect_by_name(&name, &mut p.visual_effect) {
            let fx = p.visual_effect.clone().expect("CreateVisualEffect succeeded without effect");
            if let Some(p13) = self.void_param13.get() {
                fx.set_void_params(VisualEffectParamType(13), &[p13]);
            }
            fx.start(self.base.f1e0());
        }
        p
    }

    /// Hands the particle off to the chained system, where it is reborn: age 0, life drawn uniformly from the chained description's range using the shared random generator, and alive.
    /// If the chained description has a name different from this effect's name, the attached effect takes the transform of the old one (effect and source transforms). The old effect is stopped and released, and `<name>_slave` is created for the chained name. If that succeeds, the old effect transform is applied as both the effect and source transform, `SetVoidParams(13)` is called and the effect is started.
    /// A chained system without a model (and which is not this one) takes this effect's values. It is stopped and started with 0. If a flag in the chained description is set, `InitEffectsParticle` runs. If another flag is set, the random walk takes the particle's velocity with y = 0 and clock 0, and `UpdateRandomWalk(0)` runs.
    /// Finally the particle is added to the chained system.
    /// With no chained system this panics, because the chained system is dereferenced.
    pub fn hand_off_particle_to_chain_system(&self, mut p: Box<MBParticle>) {
        let cd = self
            .with_chain(|c| c.base.description())
            .expect("HandOffParticleToChainSystem: no chained system")
            .expect("HandOffParticleToChainSystem: chained one without a description");
        p.base.words_4[0] = 0;
        let life = PARTICLES_EFFECT_RANDOM
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .random_double_range_uniform(f64::from(cd.base.float_18), f64::from(cd.base.float_1c));
        p.base.words_4[1] = (life.to_f32_lossy()).to_bits();
        p.base.alive = 1;
        if !cd.base.string_1d0.is_empty() {
            let mine = self.base.description().expect("HandOffParticleToChainSystem: no description");
            if cd.base.string_1d0 != mine.base.string_1d0 {
                let mut effect_t = identity_transform();
                let mut source_t = identity_transform();
                if let Some(fx) = p.visual_effect.clone() {
                    fx.get_effect_transform(&mut effect_t);
                    fx.get_source_transform(&mut source_t);
                    fx.stop(self.base.f1e4());
                    drop(fx);
                    p.visual_effect = None;
                }
                let em = ctx().try_effects_manager().expect("SL::spEffectsManager");
                let name = format!("{}_slave", String::from_utf8_lossy(&cd.base.string_1d0));
                drop(p.visual_effect.take());
                if em.create_visual_effect_by_name(&name, &mut p.visual_effect) {
                    let fx = p.visual_effect.clone().expect("CreateVisualEffect succeeded without effect");
                    fx.set_effect_transform(&effect_t);
                    fx.set_source_transform(&effect_t);
                    if let Some(p13) = self.void_param13.get() {
                        fx.set_void_params(VisualEffectParamType(13), &[p13]);
                    }
                    fx.start(self.base.f1e0());
                }
            }
        }
        if let Some(model) = self.model() {
            let c = self.chain().expect("HandOffParticleToChainSystem: no chained system");
            if !std::ptr::eq(Rc::as_ptr(&c), std::ptr::from_ref::<Self>(self)) && c.model.borrow().is_none() {
                *c.model.borrow_mut() = Some(model);
                let mine = self.animated.borrow().clone();
                if !same_rc(c.animated.borrow().as_ref(), mine.as_ref()) {
                    let old = c.animated.replace(mine);
                    drop(old);
                }
            }
        }
        self.with_chain(move |c| {
            if !c.base.is_started() {
                c.base.start(c, VisualEffectTransitionType(0));
            }
            if cd.base.qword_10 & 0x200 != 0 {
                c.base.init_effects_particle(&mut p);
            }
            if cd.base.qword_0 & 0x80_0000 != 0 {
                let v = p.velocity();
                c.base.set_f1a8([v.x, 0.0, v.z]);
                c.base.set_f1a0(0.0);
                c.base.update_random_walk(0.0);
            }
            c.base.add_particle(p);
        });
    }

    /// Destroys a particle. If there is a chained system and the particle has reached the end of its life, it is handed off to that system instead.
    /// Otherwise the attached effect is stopped and released. If the description names a `<name>_death` effect and the stop flag is clear, that effect is created at the particle's position composed with the transform, given the source transform, sent `SetVoidParams(13)` and started with 0.
    /// The particle is then freed and the death effect released.
    /// Finally, if a chained system exists and is not marked for delayed stop with its flag clear, it is stopped with `Stop(0)`.
    pub fn destroy_particle(&self, mut p: Box<MBParticle>) {
        if self.chain.borrow().is_none() || !(p.age() >= p.life()) {
            if let Some(fx) = p.visual_effect.clone() {
                fx.stop(self.base.f1e4());
                drop(fx);
                p.visual_effect = None;
            }
            let mut death: Option<Rc<dyn VisualEffectInterface>> = None;
            if self.st.borrow().has_death_effect && self.base.f1e4().0 == 0 {
                let em = ctx().try_effects_manager().expect("SL::spEffectsManager");
                let desc = self.base.description().expect("DestroyParticle: no description");
                let name = format!("{}_death", String::from_utf8_lossy(&desc.base.string_1d0));
                if em.create_visual_effect_by_name(&name, &mut death) {
                    let fx = death.clone().expect("CreateVisualEffect succeeded without effect");
                    let local = translation_transform([p.base.position_c.x, p.base.position_c.y, p.base.position_c.z]);
                    let t = self.base.transform_11c();
                    let mut world =
                        Transform { generation: 0, flags: t.flags, rot: mat3(rot9(&t)), trans_scale: t.trans_scale };
                    world.mul_assign(&local);
                    fx.set_source_transform(&world);
                    if let Some(p13) = self.void_param13.get() {
                        fx.set_void_params(VisualEffectParamType(13), &[p13]);
                    }
                    fx.start(VisualEffectTransitionType(0));
                }
            }
            // the original's second release of the attached effect finds nothing (already zeroed
            // above).
            drop(p);
            drop(death);
        } else {
            self.hand_off_particle_to_chain_system(p);
        }
        if self.chain.borrow().is_none() || self.base.f38() != 0 || !self.base.is_in_delayed_stop() {
            return;
        }
        self.with_chain(|c| c.stop(VisualEffectTransitionType(0)));
    }
}

/// Releases the chained system, then the processor's description, the model processor, and the two remaining fields, in that order.
/// The base effect is dropped last, after these fields.
impl<B: ParticlesEffectBase> Drop for ModelBasedParticlesEffect<B> {
    fn drop(&mut self) {
        if let Some(c) = self.chain.get_mut().take() {
            c.base.base_release(&c);
        }
        let pr = self.processor.get_mut();
        drop(pr.description.take());
        drop(std::mem::replace(&mut pr.base, ModelProcessor::new()));
        drop(self.animated.get_mut().take());
        drop(self.model.get_mut().take());
    }
}

/// The real base of the model-based particles effect: the particles effect, whose particle list
/// holds the model-based particle records.
pub struct ModelBasedBase {
    /// The base particles effect, embedded as the first field.
    pub effect: crate::particles_effect::ParticlesEffect,
}

impl ModelBasedBase {
    pub fn new() -> Self {
        Self { effect: crate::particles_effect::ParticlesEffect::new() }
    }
}

impl Default for ModelBasedBase {
    fn default() -> Self {
        Self::new()
    }
}

impl ParticlesEffectBase for ModelBasedBase {
    fn base_init(&self, _this: &ModelBasedParticlesEffect<Self>) -> bool {
        self.effect.init_impl()
    }
    fn base_shutdown(&self, this: &ModelBasedParticlesEffect<Self>) {
        self.effect.shutdown_impl(this);
    }
    fn base_stop(&self, this: &ModelBasedParticlesEffect<Self>, t: VisualEffectTransitionType) -> bool {
        self.effect.stop_impl(this, t)
    }
    fn base_set_void_params(
        &self,
        this: &ModelBasedParticlesEffect<Self>,
        p: VisualEffectParamType,
        a: &[*mut c_void],
    ) -> bool {
        self.effect.set_void_params_impl(this, p, a)
    }
    fn base_set_description(&self, this: &ModelBasedParticlesEffect<Self>, d: &Rc<FxParticlesDescription>) {
        self.effect.set_description_impl(this, d);
    }
    fn initialized(&self) -> bool {
        self.effect.sim.initialized.get()
    }
    /// The live particles: the particle count of the particle simulator base.
    fn f38(&self) -> i32 {
        self.effect.sim.particle_count.get()
    }
    fn description(&self) -> Option<Rc<FxParticlesDescription>> {
        self.effect.description.borrow().clone()
    }
    fn transform_e4(&self) -> Transform {
        self.effect.st.borrow().xf_effect.clone()
    }
    fn transform_11c(&self) -> Transform {
        self.effect.st.borrow().xf_source.clone()
    }
    fn f160(&self) -> f32 {
        self.effect.st.borrow().frame_dt
    }
    fn f168(&self) -> f64 {
        self.effect.st.borrow().time_since_start
    }
    fn f194(&self) -> [f32; 3] {
        self.effect.st.borrow().frame_velocity
    }
    fn f1e0(&self) -> VisualEffectTransitionType {
        VisualEffectTransitionType(self.effect.st.borrow().start_transition.cast_unsigned())
    }
    fn f1e4(&self) -> VisualEffectTransitionType {
        VisualEffectTransitionType(self.effect.st.borrow().stop_transition.cast_unsigned())
    }
    fn bounds(&self) -> [f32; 6] {
        self.effect.st.borrow().emitter_box
    }
    fn set_bounds(&self, b: [f32; 6]) {
        self.effect.st.borrow_mut().emitter_box = b;
    }
    fn f210(&self) -> [f32; 3] {
        self.effect.st.borrow().vec_210
    }
    /// The last float of the four-float block.
    fn f228(&self) -> f32 {
        self.effect.st.borrow().float_params_21c[3]
    }
    /// The global params pointer read unchecked (null panics, the original crashes); the values
    /// `f14[7..12]` of the global effect params.
    fn global_params(&self) -> FakePerspectiveParams {
        let g = self.effect.global_params.borrow().clone().expect("cSC4ParticlesEffect +0x240 is null");
        FakePerspectiveParams {
            scale_threshold: g.unused_14[7],
            scale_range: g.unused_14[8],
            collision_extent: g.unused_14[9],
            collision_push: g.unused_14[10],
            depth_scale: g.unused_14[11],
        }
    }
    fn take_particles(&self) -> Vec<Box<MBParticle>> {
        std::mem::take(&mut *self.effect.sim.particles.borrow_mut())
    }
    fn put_particles(&self, mut l: Vec<Box<MBParticle>>) {
        let mut cur = self.effect.sim.particles.borrow_mut();
        l.append(&mut cur);
        *cur = l;
    }
    fn base_add_ref(&self) -> u32 {
        self.effect.add_ref_impl()
    }
    fn base_release(&self, this: &ModelBasedParticlesEffect<Self>) -> u32 {
        self.effect.release_impl(this)
    }
}

impl ParticlesEffectChainBase for ModelBasedBase {
    /// Initialises the effects-particle part of the particle.
    fn init_effects_particle(&self, p: &mut MBParticle) {
        self.effect.init_effects_particle(p);
    }
    /// Advances the random-walk motion by the given time step.
    fn update_random_walk(&self, dt: f32) {
        self.effect.update_random_walk(dt);
    }
    /// Returns whether the effect has been started.
    fn is_started(&self) -> bool {
        self.effect.is_started_impl()
    }
    /// Starts the effect with the given transition type.
    fn start(&self, this: &ModelBasedParticlesEffect<Self>, t: VisualEffectTransitionType) {
        self.effect.start_impl(this, t);
    }
    /// Whether the particle simulator is in a delayed stop.
    fn is_in_delayed_stop(&self) -> bool {
        self.effect.sim.in_delayed_stop.get()
    }
    fn set_f1a0(&self, v: f32) {
        self.effect.st.borrow_mut().random_walk_timer = v;
    }
    fn set_f1a8(&self, v: [f32; 3]) {
        self.effect.st.borrow_mut().random_walk_velocity = v;
    }
    /// Appends the particle to the simulator's list and updates the two counters.
    fn add_particle(&self, p: Box<MBParticle>) {
        crate::particle_system::ParticleSimulator::add_particle(&self.effect.sim, p);
    }
}

/// The game's model-based particles effect, as the effects manager's pool keeps it.
pub type ModelBasedParticlesEffectObj = ModelBasedParticlesEffect<ModelBasedBase>;

impl ModelBasedParticlesEffect<ModelBasedBase> {
    /// Constructs the effect over its base. The object passes itself to the base's methods as `this`, so the base's virtual calls dispatch to this type's overrides.
    pub fn new_rc() -> Rc<ModelBasedParticlesEffectObj> {
        Rc::new(Self::new(ModelBasedBase::new()))
    }

    /// The particles effect that forms the base.
    pub fn effect(&self) -> &crate::particles_effect::ParticlesEffect {
        &self.base.effect
    }
}

/// Overrides only the virtual methods this effect changes. All other methods keep the base particles effect's implementation.
impl ParticlesEffectVirtuals for ModelBasedParticlesEffect<ModelBasedBase> {
    fn effect(&self) -> &crate::particles_effect::ParticlesEffect {
        &self.base.effect
    }
    /// Stops the effect with the given transition type.
    fn stop_effect(&self, t: VisualEffectTransitionType) -> bool {
        ModelBasedParticlesEffect::stop(self, t)
    }
    /// Initialises the effect.
    fn init(&self) -> bool {
        ModelBasedParticlesEffect::init(self)
    }
    /// Shuts the effect down.
    fn shutdown(&self) {
        ModelBasedParticlesEffect::shutdown(self);
    }
    /// Sets the model instance, or clears it when `None`.
    fn set_model(&self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        ModelBasedParticlesEffect::set_model(self, model.cloned());
    }
    /// Creates a particle and always returns one (never null).
    fn create_particle(&self) -> Option<Box<EffectsParticle>> {
        Some(ModelBasedParticlesEffect::create_particle(self))
    }
    /// Destroys the particle. Passing `None` panics, because the particle's age is read.
    fn destroy_particle(&self, p: Option<Box<EffectsParticle>>) {
        ModelBasedParticlesEffect::destroy_particle(self, p.expect("DestroyParticle: null particle"));
    }
    /// Renders the active particles through the given draw context.
    fn render_active_particles(&self, dc: &dyn ParticlesDrawContext) {
        ModelBasedParticlesEffect::render_active_particles(self, dc);
    }
    /// Updates the active particles.
    fn update_active_particles(&self) {
        ModelBasedParticlesEffect::update_active_particles(self);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync_and_zeroed() {
        fn ok<T: Send + Sync>() {}
        ok::<ModelParticlesState>();
        let st = ModelParticlesState::default();
        assert!(!st.processor_ready && !st.has_slave_effect && !st.has_death_effect);
        assert_eq!(st.model_size, 0.0);
    }
}

#[cfg(test)]
mod mbp_tests;

#[cfg(test)]
mod b0375_render_tests;
