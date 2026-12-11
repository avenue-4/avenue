use std::sync::{LazyLock, Mutex};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use framework::random::Random;

/// The Hermite basis, stored row by row.
pub const HERMITE_ARRAY_44: [[f32; 4]; 4] =
    [[2.0, -2.0, 1.0, 1.0], [-3.0, 3.0, -2.0, -1.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0]];
/// The transposed Hermite basis table.
pub const HERMITE_T_ARRAY_44: [[f32; 4]; 4] =
    [[2.0, -3.0, 0.0, 1.0], [-2.0, 3.0, 0.0, 0.0], [1.0, -2.0, 1.0, 0.0], [1.0, -1.0, 0.0, 0.0]];

/// Builds the matrix from a 4x4 array: starts from all zeros, then sets `m[j][i] = a[i][j]`, which transposes the input.
const fn transpose(a: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut m = [[0.0f32; 4]; 4];
    let mut i = 0;
    while i < 4 {
        let mut j = 0;
        while j < 4 {
            m[j][i] = a[i][j];
            j += 1;
        }
        i += 1;
    }
    m
}

/// The transpose of `HERMITE_ARRAY_44`, in `m[row][col]` memory order.
pub const HERMITE: [[f32; 4]; 4] = transpose(HERMITE_ARRAY_44);
/// The transpose of the transposed Hermite basis table.
pub const HERMITE_T: [[f32; 4]; 4] = transpose(HERMITE_T_ARRAY_44);

/// Size of each effects particle allocator block: 0x44 bytes.
pub const EFFECTS_PARTICLE_ALLOCATOR_SIZE: u32 = 0x44;
/// Extra physics flag mask, `0x1800_0d00`.
pub const EXTRA_PHYSICS_FLAGS: u64 = 0x1800_0d00;
/// Special-emit flag mask.
pub const SPECIAL_EMIT: u64 = 0x7_c000;
/// Flag mask for lake and sea.
pub const FLAGS_LAKE_SEA: u64 = 0x6_0000;
/// Salt `XORed` into the seed of the particle effect random generator.
pub const PARTICLES_EFFECT_RANDOM_SALT: u32 = 0xec09_c261;

/// The particle effect random generator. It is seeded on first use or by [`global_init`], not at image load; the seed is the wall clock either way.
pub static PARTICLES_EFFECT_RANDOM: LazyLock<Mutex<Random>> = LazyLock::new(|| {
    Mutex::new(Random::new(static_random_seed(local_now(), PARTICLES_EFFECT_RANDOM_SALT)).game_static())
});

/// Initializes the module's constants and random generator: the colour and percentage constants (compile-time here), `HERMITE`/`HERMITE_T`, and the random generator seeded from local time as a program-start generator's ([`static_random_seed`]), `XORed` with 0xec09c261. Also sets the allocator size and flag constants above.
pub fn global_init() {
    LazyLock::force(&PARTICLES_EFFECT_RANDOM);
}

// ===================================================================== ParticlesEffect (R-O0-05a)

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use ::av_lib::occupant::{CLSID_OCCUPANT, Occupant};
use ::av_lib::primitive_pool::PrimitivePool;
use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use ::av_scene3d::utilities::random_direction2;
use av_api::prelude::ctx;
use av_iface::types::{BoundingBox, Matrix3, Transform, Vector3};
use av_iface::*;

use crate::geometry_sourced_particles_effect::GSDrawAttributes;
use crate::model_based_particles_effect::FakePerspectiveView;
use crate::particle_system::{
    BaseParticle, ParticleRecord, ParticleSimulator, ParticleSimulatorBase, simulator_add_ref,
    simulator_check_for_stop, simulator_init, simulator_ref_count, simulator_shutdown, simulator_start, simulator_stop,
};
use crate::particles_description::{FxParticlesDescription, TimedEffect};
use framework::cast::*;

/// `k_zero` / `k_one`: the per-file copies the initializer sets (0.0 and 1.0).
const K_ZERO: f32 = 0.0;
const K_ONE: f32 = 1.0;
/// `kColorWhite`.
const COLOR_WHITE: Vector3 = Vector3 { x: 1.0, y: 1.0, z: 1.0 };
/// The `2 * pi` float of `UpdateRandomWalk` (0x40c90fdb).
const TWO_PI: f32 = 6.283_185_5;

/// `atan2f`, `sincosf` and `sinf` come from [`framework::x86_libm`], which emulates the `x86_64` libm bit for bit.
use framework::x86_libm::{atan2f, sincosf, sinf};

/// Floor for the curve lookup in `UpdateAttractor`: computes `bits((-0.5 + x) + 12582912.0) - 0x4b400000`, adding one more when that plus one, as an int, is exactly `x`.
fn floor_magic(x: f32) -> u32 {
    let bits = ((-0.5f32 + x) + 12_582_912.0f32).to_bits();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001);
    if x == hi.cast_signed().to_f32_lossy() { hi } else { lo }
}

/// The identity transform set up by the constructor (counter and kind zeroed, rotation identity,
/// translation zero, scale 1.0).
fn identity_transform() -> Transform {
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 { rows: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)] },
        trans_scale: [K_ZERO, K_ZERO, K_ZERO, 1.0],
    }
}

/// A timed effect: its name (a `std::string` at offset 0) and its time (an f32 at offset 0x18), which `LaunchTimedEffects` reads inline.
fn timed_effect_fields(e: &TimedEffect) -> (&[u8], f32) {
    (&e.name, e.time)
}

/// A particle of the effect. It holds a base particle (alive flag, age, life and position) and the
/// effect's own fields: velocity, size, spin, alpha and colour.
///
/// The same record carries the tail of a model-based particle, the particle of the model-based
/// particles effect, which extends this one: the base's list holds both kinds, and the base code
/// reads only the fields before the tail.
/// Unlike the original game, one Rust type covers the two classes, so one list serves the base and
/// the derived effect; a plain particle leaves the tail at its default.
#[derive(Clone, Default)]
pub struct EffectsParticle {
    pub base: BaseParticle,
    pub tail_words: [u32; 10],
    /// The index of the quad triangle of a geometry-sourced particle.
    pub quad_tri_index: u32,
    /// The visual effect attached to the particle (named "<name>_slave").
    pub visual_effect: Option<Rc<dyn VisualEffectInterface>>,
    /// The animation frame (accumulated).
    pub anim_frame: f32,
    /// The roll.
    pub roll: f32,
    /// The heading in turns (-999 = not yet).
    pub heading: f32,
}

impl std::fmt::Debug for EffectsParticle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SC4EffectsParticle")
            .field("base", &self.base)
            .field("f1c", &self.tail_words)
            .field("quad_tri_index", &self.quad_tri_index)
            .field("visual_effect", &self.visual_effect.as_ref().map(Rc::as_ptr))
            .field("anim_frame", &self.anim_frame)
            .field("roll", &self.roll)
            .field("heading", &self.heading)
            .finish()
    }
}

/// Field by field; the attached effect (`visual_effect`) compares by identity.
impl PartialEq for EffectsParticle {
    fn eq(&self, o: &Self) -> bool {
        let fx = match (&self.visual_effect, &o.visual_effect) {
            (None, None) => true,
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            _ => false,
        };
        self.base == o.base
            && self.tail_words == o.tail_words
            && self.quad_tri_index == o.quad_tri_index
            && fx
            && self.anim_frame.to_bits() == o.anim_frame.to_bits()
            && self.roll.to_bits() == o.roll.to_bits()
            && self.heading.to_bits() == o.heading.to_bits()
    }
}

impl EffectsParticle {
    fn word(&self, off: usize) -> f32 {
        f32::from_bits(self.tail_words[(off - 0x1c) / 4])
    }
    fn set_word(&mut self, off: usize, v: f32) {
        self.tail_words[(off - 0x1c) / 4] = v.to_bits();
    }
    /// The age (a float in the base particle).
    pub fn age(&self) -> f32 {
        f32::from_bits(self.base.words_4[0])
    }
    /// The life (a float in the base particle).
    pub fn life(&self) -> f32 {
        f32::from_bits(self.base.words_4[1])
    }
    /// The velocity.
    pub fn velocity(&self) -> Vector3 {
        Vector3 { x: self.word(0x1c), y: self.word(0x20), z: self.word(0x24) }
    }
    pub fn set_velocity(&mut self, v: Vector3) {
        self.set_word(0x1c, v.x);
        self.set_word(0x20, v.y);
        self.set_word(0x24, v.z);
    }
    /// The size.
    pub fn size(&self) -> f32 {
        self.word(0x28)
    }
    /// The spin (turns per unit of the description's curve).
    pub fn spin(&self) -> f32 {
        self.word(0x30)
    }
    /// The alpha.
    pub fn alpha(&self) -> f32 {
        self.word(0x34)
    }
    /// The colour.
    pub fn colour(&self) -> [f32; 3] {
        [self.word(0x38), self.word(0x3c), self.word(0x40)]
    }
}

impl ParticleRecord for EffectsParticle {
    /// The record zeroed; the effect's own `CreateParticle` (another sheet) fills it.
    fn new_record() -> Self {
        Self::default()
    }
    fn particle_mut(&mut self) -> &mut BaseParticle {
        &mut self.base
    }
}

/// The global effect parameters, as the particles effect reads them through `global_params`: the
/// wind vector used by Update and `SetCitySideEmissionVolume`. The other fields are described
/// alongside the code that reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlobalEffectParams {
    pub rate_scale: f32,
    pub size_scale: f32,
    pub wind_x: f32,
    pub wind_y: f32,
    pub wind_z: f32,
    /// Not read by the particles effect.
    pub unused_14: [f32; 12],
    /// The cap of a particle's size (`ProcessParticle`, R-O0-05b).
    pub size_cap: f32,
}

/// Trait for the draw-context calls `Update` makes: setting the self-lit shade, resetting the model-view transform, setting render state, and resetting shade. The concrete draw context belongs to the renderer, which implements this trait.
pub trait ParticlesDrawContext {
    fn set_self_lit_shade(&self, c: &Vector3);
    fn reset_model_view_transform(&self);
    fn set_render_state(&self, s: &PackedRenderStateBits);
    fn reset_shade(&self);
    /// Integer at offset 0x18 of the draw context. Once per frame, preparing for rendering compares it with the value at offset 0xe0 and stores it there.
    fn f18(&self) -> i32;
    /// The six camera floats of a sub-object of the draw context, which `PrepareForRendering`
    /// copies into the state's floats `fc8` through `fe0` (the last one as an int).
    fn camera_axes(&self) -> [f32; 6];
    /// Sets the texture for a stage.
    fn set_texture(&self, id: u32, stage: i32);
    /// Draws the primitive pool using this context.
    fn draw_primitive_pool(&self, pool: &mut PrimitivePool) -> u64;
    /// Sets the model transform on the mesh path of geometry-sourced particle rendering.
    fn set_model_transform(&self, t: &Transform);
    /// Sets render state from the i-th material of a mesh-and-material pair, with draw attributes.
    fn set_render_state_material(&self, m: &Material, attrs: &mut GSDrawAttributes);
    /// Renders the i-th mesh of a mesh-and-material pair.
    fn render_mesh(&self, m: &ModelMesh);
    /// The view utilities at offset 0x28 of the draw context, which model-based particle rendering (`RenderActiveParticles`, `ApplyFakePerspective`) reads: offset 0x44 is the camera, 0x5c the view direction, and 0x68 and 0x74 the screen axes.
    fn model_view(&self) -> FakePerspectiveView;
    /// The draw context itself, passed to the model instance's draw call in `RenderActiveParticles`.
    fn draw_context(&self) -> &::av_scene3d::draw_context::DrawContext;
}

/// The draw context as the primitive pool's draw sees it: `set_vertex_buffer`, `draw_prims` and `draw_prims_indexed`. The driver calls return nothing here, so their results are 0.
struct PoolDc<'a>(&'a ::av_scene3d::draw_context::DrawContext);

impl ::av_lib::primitive_pool::PrimitivePoolDrawContext for PoolDc<'_> {
    /// Sets the vertex buffer for the given vertex format, count and vertex data.
    fn set_vertex_buffer(&mut self, format: i32, count: u32, vertices: &[u8]) -> u64 {
        // SAFETY: the pool's vertex vector outlives the draws that follow in Draw.
        unsafe { self.0.set_vertex_buffer(format.cast_unsigned(), count, vertices.as_ptr()) };
        0
    }
    /// Draws `count` primitives of type `prim` starting at `start`.
    fn draw_prims(&mut self, prim: i32, start: i32, count: i32) -> u64 {
        self.0.draw_prims(prim.cast_unsigned(), start, count);
        0
    }
    /// Draws `count` indexed primitives of type `prim`, using `indices`.
    fn draw_prims_indexed(&mut self, prim: i32, count: i32, indices: &[u16]) -> u64 {
        self.0.draw_prims_indexed(prim.cast_unsigned(), count, indices);
        0
    }
}

/// The av_scene3d draw context as the renderer's context. `set_self_lit_shade` and the remaining reads
/// are documented with their own code.
impl ParticlesDrawContext for ::av_scene3d::draw_context::DrawContext {
    /// Sets the self-lit shade from a vector.
    fn set_self_lit_shade(&self, c: &Vector3) {
        ::av_scene3d::draw_context::DrawContext::set_self_lit_shade(self, c);
    }
    /// The rotation word at offset 0x18 (within the 0x04..0x24 rotation block), read when preparing for rendering.
    fn f18(&self) -> i32 {
        self.view_params.get()[5].cast_signed()
    }
    /// Camera axes at offsets 0x68..0x7c, reached through the view-utilities pointer at 0x28. No null check is made on that pointer.
    fn camera_axes(&self) -> [f32; 6] {
        let holder = self.view_utilities.borrow().clone().expect("SC4DrawContext +0x28 (SC4ViewUtilities) is null");
        let vu = holder.view_utilities().expect("SC4DrawContext +0x28 is the game's SC4ViewUtilities");
        let (r, u) = (vu.right(), vu.up());
        [r[0], r[1], r[2], u[0], u[1], u[2]]
    }
    /// Draws the primitive pool using this context.
    fn draw_primitive_pool(&self, pool: &mut PrimitivePool) -> u64 {
        pool.draw(&mut PoolDc(self))
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    fn set_render_state(&self, s: &PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, s);
    }
    /// Resets shade.
    fn reset_shade(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_shade(self);
    }
    /// Sets the texture for a stage.
    fn set_texture(&self, id: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, id.cast_signed(), stage);
    }
    /// Sets the model transform.
    fn set_model_transform(&self, t: &Transform) {
        ::av_scene3d::draw_context::DrawContext::set_model_transform(self, t);
    }
    /// Sets render state from a material and draw attributes. The material is the av_scene3d material behind the mesh-and-material pair; only the attributes are read.
    fn set_render_state_material(&self, m: &Material, attrs: &mut GSDrawAttributes) {
        let p = std::ptr::from_ref::<Material>(m).cast_mut();
        self.set_render_state_material_ptr(p, &attrs.words());
    }
    /// Renders a mesh from the arrays behind the three pointers of the mesh-and-material pair.
    fn render_mesh(&self, m: &ModelMesh) {
        self.render_mesh_ptr(std::ptr::from_ref::<ModelMesh>(m).cast_mut());
    }
    /// Camera at 0x44, view direction at 0x5c, and screen axes at 0x68 and 0x74, reached through the pointer at 0x28. Reads are unchecked, so a null pointer at 0x28 panics.
    fn model_view(&self) -> FakePerspectiveView {
        let holder = self.view_utilities.borrow().clone().expect("SC4DrawContext +0x28 (SC4ViewUtilities) is null");
        let vu = holder.view_utilities().expect("SC4DrawContext +0x28 is the game's SC4ViewUtilities");
        FakePerspectiveView {
            camera_position: vu.eye(),
            view_direction: vu.view_dir(),
            screen_axis_1: vu.right(),
            screen_axis_2: vu.up(),
        }
    }
    fn draw_context(&self) -> &::av_scene3d::draw_context::DrawContext {
        self
    }
}

/// Virtual hooks that this effect's own logic calls through `this`. The geometry-sourced and model-based effect variants override some of them. The methods that call them take the most derived object as `this`, since there is no stored back-pointer. The provided methods are this type's own implementations; the ones for other types are still `todo!`.
pub trait ParticlesEffectVirtuals {
    fn effect(&self) -> &ParticlesEffect;
    /// slot 9 Init.
    fn init(&self) -> bool {
        self.effect().init_impl()
    }
    /// slot 10 Shutdown.
    fn shutdown(&self) {
        self.effect().shutdown_impl(self);
    }
    /// slot 13 `SetModel`.
    fn set_model(&self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        self.effect().set_model_impl(model);
    }
    /// slot 14 `SetTarget`.
    fn set_target(&self, target: &Vector3) {
        self.effect().set_target_impl(target);
    }
    /// slot 16 PrepareForRendering(DrawContext*).
    fn prepare_for_rendering(&self, dc: &dyn ParticlesDrawContext) {
        self.effect().prepare_for_rendering_impl(dc);
    }
    /// slot 17 `GenerateNewParticles()`.
    fn generate_new_particles(&self) {
        self.effect().generate_new_particles_impl(self);
    }
    fn set_primitive_pool_format(&self, pool: &RefCell<PrimitivePool>) {
        self.effect().set_primitive_pool_format_impl(pool);
    }
    /// Returns a new particle, or `None` when there is none. This implementation never returns `None`.
    fn create_particle(&self) -> Option<Box<EffectsParticle>> {
        Some(self.effect().create_particle_impl())
    }
    /// Named `stop_effect` rather than `stop`, so it does not clash with the component effect's `stop` method and calls stay unambiguous.
    fn stop_effect(&self, t: VisualEffectTransitionType) -> bool {
        self.effect().stop_impl(self, t)
    }
    fn destroy_particle(&self, p: Option<Box<EffectsParticle>>) {
        self.effect().destroy_particle_impl(p);
    }
    /// slot 21 RenderActiveParticles(DrawContext*).
    fn render_active_particles(&self, dc: &dyn ParticlesDrawContext) {
        self.effect().render_active_particles_impl(dc);
    }
    fn render_active_particles_vb(&self, dc: &dyn ParticlesDrawContext) {
        self.effect().render_active_particles_vb_impl(dc);
    }
    fn update_active_particles(&self) {
        self.effect().update_active_particles_impl();
    }
    fn update_particle_physics(&self, p: &mut EffectsParticle, dt: f32) -> bool {
        self.effect().update_particle_physics_impl(p, dt)
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ParticlesEffectState>();
};

/// The plain data of the particles effect. The transforms are `Transform`s: a counter, a kind,
/// rotation rows, and `f28`, which holds translation and scale.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticlesEffectState {
    /// The first texture id of the binding (`set_texture`).
    pub texture_id: u32,
    /// Zeroed by the constructor.
    pub camera_axes: [f32; 6],
    /// Set to -1 when the description is set.
    pub frame_counter: i32,
    /// The effect transform.
    pub xf_effect: Transform,
    /// The source transform.
    pub xf_source: Transform,
    /// Set through float parameter 15.
    pub velocity_offset: [f32; 3],
    /// The time step (dt) of the last Update.
    pub frame_dt: f32,
    /// Time since Start (a double).
    pub time_since_start: f64,
    /// Start had a transition; the first Update adds the description's value.
    pub start_had_transition: bool,
    /// The emission counters (1 / life). The fraction of a particle that `AddRateCurveParticles`
    /// carries to the next frame (a float).
    pub emission_accumulator: f64,
    pub next_burst_time: u32,
    pub emission_rate: f64,
    pub carried_fraction: f32,
    /// The velocity of the frame (Update).
    pub frame_velocity: [f32; 3],
    /// Random walk timer.
    pub random_walk_timer: f32,
    /// Random walk velocity.
    pub random_walk_velocity: [f32; 3],
    pub has_access_dir: u8,
    pub access_direction: [f32; 3],
    /// Attractor force, applied by `UpdateAttractor`.
    pub attractor_force: [f32; 3],
    /// Attractor position; its strength.
    pub attractor_pos: [f32; 3],
    pub attractor_strength: f32,
    /// Transition of Start; transition of Stop; random value of Start.
    pub start_transition: i32,
    pub stop_transition: i32,
    pub wait_remaining: f32,
    /// Emitter centre.
    pub emitter_center: [f32; 3],
    /// Emitter box (min xyz, max xyz).
    pub emitter_box: [f32; 6],
    pub vec_210: [f32; 3],
    /// Set through float parameters 258, -, 0 and 3.
    pub float_params_21c: [f32; 4],
    /// The colour, set by the float-parameter setter with type 4.
    pub color: [f32; 3],
    /// Set by the float-parameter setter with types 2 and 1: the first is the value for type 2, the
    /// second for type 1.
    pub param_type2_value: f32,
    pub param_type1_value: f32,
    /// The terrain size in x and z, then the sea level.
    pub terrain_size_x: f32,
    pub terrain_size_z: f32,
    pub sea_level: f32,
    /// The emission volume: minimum xyz, then maximum xyz.
    pub emission_volume: [f32; 6],
    /// Whether the effects "<name>_terrain" and "<name>_water" exist.
    /// The third holds whether emission is suppressed.
    pub has_terrain_effect: u8,
    pub has_water_effect: u8,
    pub emission_suppressed: u8,
}

/// The simulator base is held in [`Self::sim`].
pub struct ParticlesEffect {
    /// The base particle simulator.
    pub sim: ParticleSimulatorBase<EffectsParticle>,
    /// The packed render state, set by `set_draw_mode`.
    pub render_state: Cell<PackedRenderStateBits>,
    /// A reference-counted particles description.
    pub description: RefCell<Option<Rc<FxParticlesDescription>>>,
    /// A pool of primitives.
    pub primitive_pool: RefCell<PrimitivePool>,
    /// A binding to a texture, set by `set_texture`.
    pub texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// Global effect parameters, shared and read-only.
    pub global_params: RefCell<Option<Rc<GlobalEffectParams>>>,
    /// The driver's vertex buffer extension, held by reference.
    pub vertex_buffer_extension: RefCell<Option<Rc<dyn Object>>>,
    /// A terrain map handle, taken when `init_impl` runs.
    pub terrain: RefCell<Option<Rc<dyn TerrainMapInterface>>>,
    pub st: RefCell<ParticlesEffectState>,
}

impl ParticlesEffect {
    /// Builds an effect with the base initialised and a fresh primitive pool. Both transforms are identity with zero counters. An unnamed field starts at -1.0, boxes and vectors are zero, two more unnamed fields are 1, a run of four unnamed fields is (1, 1, 1, 0), and four more are 1.0.
    /// The colour is white, and the emission volume has min (1, 1, 1) and max 0.
    /// Several unnamed fields are not set here and start at zero, since they are freshly allocated memory.
    pub fn new() -> Self {
        let z = K_ZERO;
        let st = ParticlesEffectState {
            texture_id: 0,
            camera_axes: [z; 6],
            frame_counter: 0,
            xf_effect: identity_transform(),
            xf_source: identity_transform(),
            velocity_offset: [0.0; 3],
            frame_dt: 0.0,
            time_since_start: 0.0,
            start_had_transition: false,
            emission_accumulator: 0.0,
            next_burst_time: 0,
            emission_rate: -1.0,
            carried_fraction: 0.0,
            frame_velocity: [z; 3],
            random_walk_timer: 0.0,
            random_walk_velocity: [z; 3],
            has_access_dir: 0,
            access_direction: [z, 0.0, z],
            attractor_force: [0.0, z, z],
            attractor_pos: [0.0, z, 0.0],
            attractor_strength: 0.0,
            start_transition: 1,
            stop_transition: 1,
            wait_remaining: 0.0,
            emitter_center: [z; 3],
            emitter_box: [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            vec_210: [z; 3],
            float_params_21c: [1.0; 4],
            color: [COLOR_WHITE.x, COLOR_WHITE.y, COLOR_WHITE.z],
            param_type2_value: 0.0,
            param_type1_value: 0.0,
            terrain_size_x: 0.0,
            terrain_size_z: 0.0,
            sea_level: 0.0,
            emission_volume: [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            has_terrain_effect: 0,
            has_water_effect: 0,
            emission_suppressed: 0,
        };
        Self {
            sim: ParticleSimulatorBase::new(),
            render_state: Cell::new(PackedRenderStateBits::default()),
            description: RefCell::new(None),
            primitive_pool: RefCell::new(PrimitivePool::new()),
            texture: RefCell::new(None),
            global_params: RefCell::new(None),
            vertex_buffer_extension: RefCell::new(None),
            terrain: RefCell::new(None),
            st: RefCell::new(st),
        }
    }

    /// The description (the original dereferences it unchecked).
    pub fn desc(&self) -> Rc<FxParticlesDescription> {
        self.description.borrow().clone().expect("cSC4ParticlesEffect: no description (+0x48 is null)")
    }

    /// Adds a reference by delegating to the base simulator's reference count (field `sim`).
    pub fn add_ref_impl(&self) -> u32 {
        simulator_add_ref(&self.sim)
    }

    /// Does nothing.
    pub fn apply_effect_impl(&self, _t: f32) {}

    /// Returns true once initialised. Assigns the terrain map handle (assigning the same map does nothing),
    /// sets the terrain size in x to `CellCountX` * `CellWidth` and in z to `CellCountZ` * `CellWidth`,
    /// then runs the base initialisation.
    pub fn init_impl(&self) -> bool {
        if self.sim.initialized.get() {
            return true;
        }
        let new = ctx().try_terrain_map();
        let same = match (&*self.terrain.borrow(), &new) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.terrain.replace(new);
            drop(old);
        }
        let t = self.terrain.borrow().clone().expect("Init: SL::spTerrainMap is null (the original calls through it)");
        let w = t.cell_width();
        let x = t.cell_count_x().to_f32_lossy() * w;
        self.st.borrow_mut().terrain_size_x = x;
        let w = t.cell_width();
        let z = t.cell_count_z().to_f32_lossy() * w;
        self.st.borrow_mut().terrain_size_z = z;
        simulator_init(&self.sim)
    }

    /// Releases the terrain, the description and the vertex buffer extension. Each is cleared before it is released. Then the base shutdown runs.
    pub fn shutdown_impl(&self, this: &(impl ParticlesEffectVirtuals + ?Sized)) {
        let t = self.terrain.borrow_mut().take();
        drop(t);
        let d = self.description.borrow_mut().take();
        if let Some(d) = d {
            d.release();
        }
        let v = self.vertex_buffer_extension.borrow_mut().take();
        drop(v);
        simulator_shutdown(&SimFace(this));
    }

    /// Advances the random walk by `dt`: `f1a0` -= dt. While the timer is not positive, a new leg starts. The timer is redrawn from the description's timer range. A (nearly) zero velocity gets a random direction. The heading is atan2(z, x) and the speed is drawn from the description's speed
    /// range.
    /// Without the flag that enables the comparison below, the heading turns by a draw of plus or minus the turn range plus 1e-5 turns, plus or minus the turn step. With it, two candidate turns, heading plus or minus (a draw from zero to the turn range, plus the turn step), are compared
    /// against the old velocity, and the better one replaces it only if it beats the old one.
    /// Draws come from the effect's random generator `mRandom` in a fixed order.
    pub fn update_random_walk(&self, dt: f32) {
        let d = self.desc();
        let db = &d.base;
        let mut s = self.st.borrow_mut();
        let timer = s.random_walk_timer - dt;
        s.random_walk_timer = timer;
        if !(timer <= 0.0) {
            return;
        }
        let mut rng = PARTICLES_EFFECT_RANDOM.lock().unwrap();
        loop {
            let r0 = rng.random_double_range_uniform(f64::from(db.float_1f0), f64::from(db.float_1f4));
            s.random_walk_timer += r0.to_f32_lossy();
            let (x, z) = (s.random_walk_velocity[0], s.random_walk_velocity[2]);
            if f64::from(x * x + z * z) < 1e-6 {
                let [rx, rz] = random_direction2(&mut rng);
                s.random_walk_velocity[0] = rx;
                s.random_walk_velocity[2] = rz;
            }
            let heading = atan2f(s.random_walk_velocity[2], s.random_walk_velocity[0]);
            let speed =
                rng.random_double_range_uniform(f64::from(db.float_1f8), f64::from(db.float_1fc)).to_f32_lossy();
            if s.has_access_dir == 0 {
                let turn_range = (f64::from(db.float_200) + 1e-5).to_f32_lossy();
                let turn_draw =
                    rng.random_double_range_uniform(f64::from(-turn_range), f64::from(turn_range)).to_f32_lossy();
                let turned = turn_draw * TWO_PI + heading;
                let turn_step = db.float_204 * TWO_PI;
                let (sn, cs) = sincosf((if turn_draw < 0.0 { -turn_step } else { turn_step }) + turned);
                s.random_walk_velocity = [cs * speed, 0.0, sn * speed];
            } else {
                let jitter = rng.random_double_range_uniform(0.0, f64::from(db.float_200)).to_f32_lossy();
                let offset_angle = (jitter + db.float_204) * TWO_PI;
                let fwd_angle = heading + offset_angle;
                let back = heading - offset_angle;
                let (s1, c1) = sincosf(fwd_angle);
                let (fwd_x, fwd_z) = (c1 * speed, s1 * speed);
                let (s2, c2) = sincosf(back);
                let (alt_x, alt_z) = (c2 * speed, s2 * speed);
                let [x, y, z] = s.random_walk_velocity;
                let len = (z * z + (y * y + x * x)).sqrt();
                let [bx, by, bz] = s.access_direction;
                let cur_dot = speed * (x * bx + y * by + z * bz) / len;
                let zero_term = by * 0.0;
                let fwd_score = fwd_z * bz + (fwd_x * bx + zero_term);
                let alt_score = bx * alt_x + zero_term + bz * alt_z;
                if fwd_score > alt_score {
                    if fwd_score > cur_dot {
                        s.random_walk_velocity = [fwd_x, 0.0, fwd_z];
                    }
                } else if alt_score > cur_dot {
                    s.random_walk_velocity = [alt_x, 0.0, alt_z];
                }
            }
            if !(0.0 >= s.random_walk_timer) {
                break;
            }
        }
    }

    /// Starts the effect with an optional transition. With a transition, a description with a certain field set and lacking flag bit 3 does not start. Otherwise the base Start runs, the counters are cleared, and an unnamed state field is set to the description's base value.
    /// Flag bit 23 starts the random walk. It draws one value per axis from the description's axis range (the y draw is discarded). It then either calls `update_random_walk(0)` (when bit 24 is clear), or scales the velocity to a draw of the description's speed range and draws
    /// the timer from its timer range.
    /// Flag bit 25 sets the sea access value from the sea access of the emitter's cell, found with the city's position-to-cell lookup and the seaport developer's cell sea-access query, brought into the source frame.
    /// Finally one unnamed field is a draw from a description range (or another range, or zero), another unnamed field is the transition, a third is 0, and `f170` is transition != 0.
    pub fn start_impl(&self, this: &(impl ParticlesEffectVirtuals + ?Sized), transition: VisualEffectTransitionType) {
        let a2 = transition.0;
        let d = self.desc();
        let db = &d.base;
        if a2 != 0 && db.dword_24 != 0 && (db.qword_0 & 8) == 0 {
            return;
        }
        if !simulator_start(&SimFace(this)) {
            return;
        }
        {
            let mut s = self.st.borrow_mut();
            s.emission_accumulator = 0.0;
            s.next_burst_time = 0;
            s.time_since_start = 0.0;
            s.carried_fraction = 0.0;
            s.frame_velocity = [db.float_138, db.float_13c, db.float_140];
        }
        if (db.qword_0 >> 23) & 1 == 0 {
            self.st.borrow_mut().random_walk_velocity = [0.0; 3];
        } else {
            let mut rng = PARTICLES_EFFECT_RANDOM.lock().unwrap();
            let x = rng.random_double_range_uniform(f64::from(db.float_3c), f64::from(db.float_48)).to_f32_lossy();
            rng.random_double_range_uniform(f64::from(db.float_40), f64::from(db.float_4c));
            let z = rng.random_double_range_uniform(f64::from(db.float_44), f64::from(db.float_50)).to_f32_lossy();
            let mut s = self.st.borrow_mut();
            s.random_walk_velocity = [x, 0.0, z];
            if (db.qword_0 >> 24) & 1 == 0 {
                s.random_walk_timer = 0.0;
                drop(s);
                drop(rng);
                self.update_random_walk(0.0);
            } else {
                let speed_draw = rng.random_double_range_uniform(f64::from(db.float_1f8), f64::from(db.float_1fc));
                let [vel_x, y, z] = s.random_walk_velocity;
                let len_sq = z * z + (vel_x * vel_x + y * y);
                if len_sq > 0.0 {
                    let inv_len = speed_draw.to_f32_lossy() / len_sq.sqrt();
                    s.random_walk_velocity = [vel_x * inv_len, y * inv_len, z * inv_len];
                }
                let timer_draw = rng.random_double_range_uniform(f64::from(db.float_1f0), f64::from(db.float_1f4));
                s.random_walk_timer = timer_draw.to_f32_lossy();
            }
        }
        if (db.qword_0 >> 25) & 1 != 0 {
            self.st.borrow_mut().has_access_dir = 1;
            let city = ctx().try_city().expect("Start: SL::spCity is null");
            let (px, pz) = {
                let s = self.st.borrow();
                (s.emitter_center[0], s.emitter_center[2])
            };
            let (mut cx, mut cz) = (0i32, 0i32);
            city.position_to_cell(px, pz, &mut cx, &mut cz);
            let port = city.get_seaport_developer().expect("Start: no seaport developer");
            let sea_access = port.get_cell_sea_access(cx.cast_unsigned(), cz.cast_unsigned()).trunc::<u8>();
            let dir = if sea_access & 1 != 0 {
                Some((0.0f32, -1.0f32))
            } else if sea_access & 2 != 0 {
                Some((-1.0, 0.0))
            } else if sea_access & 8 != 0 {
                Some((0.0, 1.0))
            } else if sea_access & 4 != 0 {
                Some((1.0, 0.0))
            } else {
                None
            };
            let mut s = self.st.borrow_mut();
            match dir {
                None => s.has_access_dir = 0,
                Some((access_x, access_z)) => {
                    s.access_direction = [access_x, 0.0, access_z];
                    if s.has_access_dir != 0 {
                        let r = s.xf_source.rot.rows;
                        let dir_y = r[0].x * access_x + r[1].x * 0.0 + r[2].x * access_z;
                        let wall_dist = r[0].y * access_x + r[1].y * 0.0 + r[2].y * access_z;
                        let cell_x = access_x * r[0].z + 0.0 * r[1].z + access_z * r[2].z;
                        let cell_z = K_ONE / s.xf_source.trans_scale[3];
                        s.access_direction = [dir_y * cell_z, wall_dist * cell_z, cell_z * cell_x];
                    }
                }
            }
        }
        let edge_dist = if db.float_2c >= 0.0 {
            PARTICLES_EFFECT_RANDOM
                .lock()
                .unwrap()
                .random_double_range_uniform(f64::from(db.float_2c), f64::from(db.float_30))
                .to_f32_lossy()
        } else if db.float_34 >= 0.0 {
            PARTICLES_EFFECT_RANDOM
                .lock()
                .unwrap()
                .random_double_range_uniform(f64::from(db.float_34), f64::from(db.float_38))
                .to_f32_lossy()
        } else {
            0.0
        };
        let mut s = self.st.borrow_mut();
        s.wait_remaining = edge_dist;
        s.start_transition = a2.cast_signed();
        s.stop_transition = 0;
        s.start_had_transition = a2 != 0;
    }

    /// Sets an unnamed field to the transition, then stops the base simulator, passing whether the transition is zero
    /// and `false`.
    pub fn stop_impl(
        &self,
        this: &(impl ParticlesEffectVirtuals + ?Sized),
        transition: VisualEffectTransitionType,
    ) -> bool {
        self.st.borrow_mut().stop_transition = transition.0.cast_signed();
        simulator_stop(&SimFace(this), transition.0 == 0, false)
    }

    /// Copies both transforms, bumping the counter. Without emission suppression, and with flag bit 12 set, both translations become zero (kind `| 1`, counter bumped again). The emitter box becomes the emission volume and the centre becomes its middle.
    /// The centre is then the effect translation moved through the source transform (rotation, scale, translation), and the box moves with it.
    pub fn set_transforms_impl(&self, source_xf: &Transform, effect_xf: &Transform) {
        let d = self.desc();
        let mut s = self.st.borrow_mut();
        let old_effect_gen = s.xf_effect.generation;
        s.xf_effect.assign(source_xf);
        let old_source_gen = s.xf_source.generation;
        s.xf_source.assign(effect_xf);
        let r = effect_xf.rot.rows;
        let scale = effect_xf.trans_scale[3];
        let (mut tx, mut ty, mut tz) = (effect_xf.trans_scale[0], effect_xf.trans_scale[1], effect_xf.trans_scale[2]);
        if s.emission_suppressed == 0 && (d.base.qword_0 >> 12) & 1 != 0 {
            let k = K_ZERO;
            s.xf_effect.trans_scale[0] = k;
            s.xf_effect.trans_scale[1] = k;
            s.xf_effect.trans_scale[2] = k;
            s.xf_effect.flags = source_xf.flags | 1;
            s.xf_effect.generation = old_effect_gen.wrapping_add(2);
            s.xf_source.trans_scale[0] = k;
            s.xf_source.trans_scale[1] = k;
            s.xf_source.trans_scale[2] = k;
            s.xf_source.flags = effect_xf.flags | 1;
            s.xf_source.generation = old_source_gen.wrapping_add(2);
            let v = s.emission_volume;
            s.emitter_box = v;
            let sum_x = v[0] + v[3];
            let sum_y = v[4] + v[1];
            let sum_z = v[5] + v[2];
            s.emitter_center = [sum_x * 0.5, sum_y * 0.5, sum_z * 0.5];
            (tx, ty, tz) = (k, k, k);
        }
        let [x, y, z] = [s.xf_effect.trans_scale[0], s.xf_effect.trans_scale[1], s.xf_effect.trans_scale[2]];
        let partial_x = r[0].x * x + r[0].y * y;
        let row0_dot = r[0].z * z + partial_x;
        let row1_dot = r[1].x * x + r[1].y * y + r[1].z * z;
        let row2_dot = r[2].x * x + r[2].y * y + r[2].z * z;
        let new_x = row0_dot * scale + tx;
        let new_y = row1_dot * scale + ty;
        let new_z = row2_dot * scale + tz;
        let old = s.emitter_center;
        s.emitter_center = [new_x, new_y, new_z];
        let (dx, dy, dz) = (new_x - old[0], new_y - old[1], new_z - old[2]);
        let b = s.emitter_box;
        s.emitter_box = [dx + b[0], dy + b[1], dz + b[2], dx + b[3], dy + b[4], dz + b[5]];
    }

    /// Sets a float parameter by type: 0 sets one unnamed value, 258 sets another, 1 sets `f23c`, 2 sets `f238`, and 3 sets a third.
    /// 4 sets the colour (3 floats) and 5 sets the target. 9 sets the attractor point from a ray (origin p[0..3], direction p[3..6]) at the height of the emitter box's middle, with strength 1. 10 sets the attractor point, 11 sets its strength, and 15 sets an unnamed triple (3 floats). Other types return false. The count argument is not read.
    pub fn set_float_params_impl(
        &self,
        this: &(impl ParticlesEffectVirtuals + ?Sized),
        ty: VisualEffectParamType,
        p: &[f32],
    ) -> bool {
        match ty.0 {
            0 => self.st.borrow_mut().float_params_21c[2] = p[0],
            258 => self.st.borrow_mut().float_params_21c[0] = p[0],
            1 => self.st.borrow_mut().param_type1_value = p[0],
            2 => self.st.borrow_mut().param_type2_value = p[0],
            3 => self.st.borrow_mut().float_params_21c[3] = p[0],
            4 => self.st.borrow_mut().color = [p[0], p[1], p[2]],
            5 => {
                let t = Vector3::new(p[0], p[1], p[2]);
                this.set_target(&t);
            }
            9 => {
                let mut s = self.st.borrow_mut();
                let height_off = f32::midpoint(s.emitter_box[1], s.emitter_box[4]) - p[1];
                let scaled_dx = p[3] * height_off;
                let dir_y = p[4];
                let inv_y = K_ONE / dir_y;
                let dy_scaled = dir_y * height_off;
                let dz_scaled = height_off * p[5];
                let (x_off, y_off, z_off) = (scaled_dx * inv_y, dy_scaled * inv_y, inv_y * dz_scaled);
                s.attractor_pos = [x_off + p[0], y_off + p[1], z_off + p[2]];
                s.attractor_strength = 1.0;
            }
            10 => self.st.borrow_mut().attractor_pos = [p[0], p[1], p[2]],
            11 => self.st.borrow_mut().attractor_strength = p[0],
            15 => self.st.borrow_mut().velocity_offset = [p[0], p[1], p[2]],
            _ => return false,
        }
        true
    }

    /// Sets a void-pointer parameter. Type 7 calls `SetModel` with `p[0]`. Other types return false. `p[0]` is either null or points to a live `Rc<dyn ModelInstanceInterface>`.
    pub fn set_void_params_impl(
        &self,
        this: &(impl ParticlesEffectVirtuals + ?Sized),
        ty: VisualEffectParamType,
        p: &[*mut c_void],
    ) -> bool {
        if ty.0 != 7 {
            return false;
        }
        // SAFETY: the convention above; the reference does not outlive the call.
        let m = unsafe { (p[0] as *const Rc<dyn ModelInstanceInterface>).as_ref() };
        this.set_model(m);
        true
    }

    /// With flag bit 13 set, the side follows the wind in the global params: 2 when x > z, or 3 when x > 0, otherwise 1 when z is not positive.
    /// Sides 0..3 set the emission volume's x/z extent to one edge of the terrain, and its max y to 0 or to the terrain's z size. Other sides do nothing.
    pub fn set_city_side_emission_volume(&self, mut side: i32) {
        let d = self.desc();
        if (d.base.qword_0 >> 13) & 1 != 0 {
            let gp = *self
                .global_params
                .borrow()
                .as_ref()
                .expect("SetCitySideEmissionVolume: no global params (+0x240)")
                .as_ref();
            let (wind_x, wind_z) = (gp.wind_x, gp.wind_z);
            side += if wind_x > wind_z { i32::from(wind_x > 0.0) | 2 } else { i32::from(!(wind_z > 0.0)) };
        }
        let mut s = self.st.borrow_mut();
        let side_extent = match side {
            0 => {
                s.emission_volume[0] = 0.0;
                s.emission_volume[3] = s.terrain_size_x;
                s.emission_volume[2] = 0.0;
                0.0
            }
            1 => {
                s.emission_volume[0] = s.terrain_size_x;
                s.emission_volume[3] = s.terrain_size_x;
                s.emission_volume[2] = 0.0;
                s.terrain_size_z
            }
            2 => {
                s.emission_volume[0] = 0.0;
                s.emission_volume[3] = s.terrain_size_x;
                s.emission_volume[2] = s.terrain_size_z;
                s.terrain_size_z
            }
            3 => {
                s.emission_volume[0] = 0.0;
                s.emission_volume[2] = 0.0;
                s.emission_volume[3] = 0.0;
                s.terrain_size_z
            }
            _ => return,
        };
        s.emission_volume[5] = side_extent;
    }

    /// With flag bit 27 set, the effect translation is simply copied into the attractor point.
    /// Otherwise the pull direction is either towards the attractor point in xz (when the description's `f23c` is zero; distance is used for the curve, strength is the description's strength), or the combined attraction of the automata controllers on a dummy auto-occupant at the emitter box's middle with the description's group (direction
    /// negated and normalised, distance 0).
    /// A zero strength gives no force. Otherwise the strength times the description's curve, evaluated at distance divided by `f238` and clamped, is either applied along the direction in the source frame. With flag bit 26 set, it is stored in an unnamed field with no force.
    pub fn update_attractor(&self) {
        let d = self.desc();
        let db = &d.base;
        if (db.qword_0 >> 27) & 1 != 0 {
            let mut s = self.st.borrow_mut();
            let t = s.xf_effect.trans_scale;
            s.attractor_pos = [t[0], t[1], t[2]];
            return;
        }
        let mut l40 = Vector3::new(K_ZERO, K_ZERO, K_ZERO);
        let (dist, dir_len);
        if db.dword_23c == 0 {
            let s = self.st.borrow();
            let b = s.emitter_box;
            let mid_x = f32::midpoint(b[3], b[0]);
            let mid_z = f32::midpoint(b[5], b[2]);
            let dx = s.attractor_pos[0] - mid_x;
            let dz = s.attractor_pos[2] - mid_z;
            l40 = Vector3::new(dx, 0.0, dz);
            dist = (dx * dx + 0.0 + dz * dz).sqrt();
            if dist > 0.0 {
                let inv_dist = K_ONE / dist;
                l40 = Vector3::new(dx * inv_dist, 0.0 * inv_dist, dz * inv_dist);
            }
            dir_len = s.attractor_strength;
        } else {
            let b = self.st.borrow().emitter_box;
            let center = [f32::midpoint(b[0], b[3]), f32::midpoint(b[1], b[4]), f32::midpoint(b[2], b[5])];
            let occ = DummyAutoOccupant::new();
            occ.pos.set(center);
            occ.group.set(db.dword_23c);
            let occ_dyn: Rc<dyn OccupantInterface> = occ.clone();
            let city = ctx().try_city().expect("UpdateAttractor: SL::spCity is null");
            let mgr = city.get_automata_controller_manager().expect("UpdateAttractor: no automata controller manager");
            let (mut l48, mut l44) = (0.0f32, 0.0f32);
            let _ = mgr.get_composite_attraction_effect(Some(&occ_dyn), &mut l40, &mut l48, &mut l44);
            let (x, y, z) = (l40.x, l40.y, l40.z);
            dir_len = -(z * z + (x * x + y * y)).sqrt();
            let inv_len = K_ONE / dir_len;
            l40 = Vector3::new(x * inv_len, y * inv_len, inv_len * z);
            dist = 0.0;
        }
        let force = if dir_len == 0.0 {
            [0.0; 3]
        } else {
            let a = &db.floats_220;
            let curve_len = a.len().trunc::<u32>();
            let curve_val = if curve_len == 1 {
                a[0]
            } else {
                let last_idx = curve_len.wrapping_sub(1);
                let curve_t = dist / db.float_238;
                let curve_pos = (if curve_t < 0.0 {
                    0.0
                } else if 1.0 < curve_t {
                    1.0
                } else {
                    curve_t
                }) * last_idx.to_f32_lossy();
                let curve_idx = floor_magic(curve_pos);
                let curve_frac = curve_pos - curve_idx.to_f32_lossy();
                if curve_frac > 0.0 {
                    let curve_val = a[curve_idx as usize];
                    curve_val + curve_frac * (a[curve_idx.wrapping_add(1) as usize] - curve_val)
                } else {
                    a[curve_idx as usize]
                }
            };
            let curve_scaled = dir_len * curve_val;
            if (db.qword_0 >> 26) & 1 == 0 {
                let s = self.st.borrow();
                let r = s.xf_source.rot.rows;
                let (x, y, z) = (l40.x, l40.y, l40.z);
                let fx = r[2].x * z + (r[0].x * x + r[1].x * y);
                let fy = r[0].y * x + r[1].y * y + r[2].y * z;
                let fz = x * r[0].z + y * r[1].z + z * r[2].z;
                let scale = K_ONE / s.xf_source.trans_scale[3];
                let (push_x, push_y, push_z) = (fx * scale, fy * scale, scale * fz);
                [push_x * curve_scaled, push_y * curve_scaled, push_z * curve_scaled]
            } else {
                self.st.borrow_mut().float_params_21c[3] = curve_scaled;
                [0.0; 3]
            }
        };
        self.st.borrow_mut().attractor_force = force;
    }

    /// Creates the effect named by the description name plus `suffix`, through the effects manager, using a static name buffer that is assigned and then appended to.
    /// When created, its source transform is the identity moved to `pos` (the first two transform entries = 1, scale 1), and it starts with transition 0. The
    /// reference is then released.
    pub fn trigger_effect(&self, suffix: &[u8], pos: &Vector3) {
        let d = self.desc();
        let mut name = d.base.string_1d0.clone();
        name.extend_from_slice(suffix);
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        let name = String::from_utf8_lossy(&name[..end]).into_owned();
        let mgr = ctx().try_effects_manager().expect("TriggerEffect: SL::spEffectsManager is null");
        let mut l40: Option<Rc<dyn VisualEffectInterface>> = None;
        if mgr.create_visual_effect_by_name(&name, &mut l40) {
            let e = l40.as_ref().expect("CreateVisualEffect returned true without an effect");
            let mut t = identity_transform();
            t.generation = 1;
            t.flags = 1;
            t.trans_scale = [pos.x, pos.y, pos.z, 1.0];
            e.set_source_transform(&t);
            e.start(VisualEffectTransitionType(0));
        }
        drop(l40);
    }

    /// For every live particle and every timed effect of the description, triggers the effect at the particle's position when its time was crossed during the last frame (`age - time` in `(-dt, 0]`).
    pub fn launch_timed_effects(&self) {
        let d = self.desc();
        let dt = self.st.borrow().frame_dt;
        let window_start = 0.0f32;
        let n = self.sim.particles.borrow().len();
        for i in 0..n {
            let (alive, age, pos) = {
                let l = self.sim.particles.borrow();
                (l[i].base.alive, l[i].age(), l[i].base.position_c)
            };
            if alive == 0 {
                continue;
            }
            for e in &d.base.timed_effects {
                let (name, time) = timed_effect_fields(e);
                let elapsed = age - time;
                if window_start >= elapsed && elapsed + dt > window_start {
                    self.trigger_effect(name, &pos);
                }
            }
        }
    }

    /// Returns false when not started. On the first frame after a Start with a transition, the description's extra time value is added to dt. Stores dt in `f160`, adds it to `f168` (as a double), and sets the sea level to the terrain's sea level.
    /// Flag bit 13 calls `set_city_side_emission_volume(0)`. With an attractor curve and a positive `f238`, `update_attractor` runs. The frame velocity is the description's base velocity, plus the random walk, plus the attractor force, plus the wind times a description value.
    /// Flag bit 31 launches timed effects. Then every particle is handled. Live ones go through `update_particle_physics` and stay if it returns true. The others are removed (count decremented) and passed to `destroy_particle`.
    /// Unless emission is suppressed, the new-particle generation hook runs. With a draw context and particles, the effect prepares for rendering, sets the white self-lit shade (flag bit 0), resets the model view, applies the render state, renders via the vertex buffer or plainly, and resets the shade. Otherwise `update_active_particles`
    /// runs.
    /// Finally the stop check runs. If not stopped and flag bit 23 is set, `update_random_walk(dt)` runs. Returns true.
    pub fn update_impl(
        &self,
        this: &(impl ParticlesEffectVirtuals + ?Sized),
        dt: f32,
        dc: Option<&dyn ParticlesDrawContext>,
    ) -> bool {
        if !self.sim.started.get() {
            return false;
        }
        let d = self.desc();
        let db = &d.base;
        let mut x1 = dt;
        {
            let mut s = self.st.borrow_mut();
            if s.start_had_transition {
                x1 += db.float_28;
                s.start_had_transition = false;
            }
            s.frame_dt = x1;
            s.time_since_start += f64::from(x1);
        }
        let terrain = self.terrain.borrow().clone().expect("Update: no terrain (+0x250)");
        self.st.borrow_mut().sea_level = terrain.get_sea_level();
        if (db.qword_0 >> 13) & 1 != 0 {
            self.set_city_side_emission_volume(0);
        }
        let (attr_x, attr_y, attr_z);
        if !db.floats_220.is_empty() && db.float_238 > 0.0 {
            self.update_attractor();
            [attr_x, attr_y, attr_z] = self.st.borrow().attractor_force;
        } else {
            self.st.borrow_mut().attractor_force = [0.0; 3];
            (attr_x, attr_y, attr_z) = (0.0, 0.0, 0.0);
        }
        {
            let mut s = self.st.borrow_mut();
            let vel_x = db.float_138 + s.random_walk_velocity[0] + attr_x;
            let vel_y = db.float_13c + s.random_walk_velocity[1] + attr_y;
            let vel_z = db.float_140 + s.random_walk_velocity[2] + attr_z;
            let gp = *self.global_params.borrow().as_ref().expect("Update: no global params (+0x240)").as_ref();
            let wind_scale = db.float_144;
            s.frame_velocity =
                [gp.wind_x * wind_scale + vel_x, gp.wind_y * wind_scale + vel_y, wind_scale * gp.wind_z + vel_z];
        }
        if (db.qword_0.trunc::<u32>().cast_signed()) < 0 {
            self.launch_timed_effects();
        }
        let dt = self.st.borrow().frame_dt;
        let mut i = 0;
        loop {
            let (alive, ptr) = {
                let mut l = self.sim.particles.borrow_mut();
                if i >= l.len() {
                    break;
                }
                let p: *mut EffectsParticle = &raw mut *l[i];
                (l[i].base.alive, p)
            };
            if alive != 0 {
                // SAFETY: the particle is boxed, so its address does not move when the list grows,
                // and only this loop and Stop take particles out of the list.
                let keep = this.update_particle_physics(unsafe { &mut *ptr }, dt);
                if keep {
                    i += 1;
                    continue;
                }
            }
            let p = self.sim.particles.borrow_mut().remove(i);
            self.sim.particle_count.set(self.sim.particle_count.get().wrapping_sub(1));
            this.destroy_particle(Some(p));
        }
        if self.st.borrow().emission_suppressed == 0 {
            this.generate_new_particles();
        }
        match dc {
            Some(dc) if self.sim.particle_count.get() > 0 => {
                this.prepare_for_rendering(dc);
                if db.qword_0 & 1 != 0 {
                    dc.set_self_lit_shade(&COLOR_WHITE);
                }
                dc.reset_model_view_transform();
                dc.set_render_state(&self.render_state.get());
                if self.vertex_buffer_extension.borrow().is_none() {
                    this.render_active_particles(dc);
                } else {
                    this.render_active_particles_vb(dc);
                }
                if db.qword_0 & 1 != 0 {
                    dc.reset_shade();
                }
            }
            _ => this.update_active_particles(),
        }
        let stopped = simulator_check_for_stop(&SimFace(this));
        if !stopped && (db.qword_0 >> 23) & 1 != 0 {
            let dt = self.st.borrow().frame_dt;
            self.update_random_walk(dt);
        }
        true
    }

    /// Packs `render_state` for each mode 0..7 (alpha test, depth write, blend pair, alpha ref 0.9 or 0.5). Other modes leave it unchanged.
    pub fn set_draw_mode(&self, mode: u32) {
        let (b1, b2, a7, a8, a9, f) = match mode {
            0 => (false, true, 3, 4, 5, 0.0f32),
            1 => (false, true, 4, 4, 5, 0.0),
            2 => (false, false, -1, 4, 5, 0.0),
            3 => (true, true, 3, 4, 5, 0.9),
            4 => (true, true, 3, 4, 5, 0.5),
            5 => (false, true, 3, 4, 1, 0.0),
            6 => (false, false, -1, 4, 1, 0.0),
            7 => (false, true, 3, 0, 2, 0.0),
            _ => return,
        };
        let mut rs = self.render_state.get();
        rs.pack_render_state(true, b1, b2, true, true, 1, false, a7, a8, a9, 4, f, 1, -1);
        self.render_state.set(rs);
    }

    /// Sets `fb8` to 0. Through the system service registry, the texture binding factory is used to release the old binding, and the lookup for id fills `texture`. On success, `fb8` = the binding's first
    /// texture id.
    pub fn set_texture(&self, id: u32) {
        self.st.borrow_mut().texture_id = 0;
        let Some(factory) = ctx().try_texture_binding_factory() else { return };
        let old = self.texture.borrow_mut().take();
        drop(old);
        *self.texture.borrow_mut() = factory.get_binding_by_id(id);
        if let Some(b) = self.texture.borrow().as_ref() {
            let first = b.texture(0);
            self.st.borrow_mut().texture_id = first;
        }
    }

    /// Assigns the description with reference counting: adds a reference to the new one and releases the old. Assigning the same one does nothing. Emission is turned back on.
    /// Calls `set_draw_mode` with the description's draw mode value, `set_texture` with its texture id, and the set-primitive-pool-format hook. Sets an unnamed field to 1 / max(a description value, 1e-6).
    /// Resets the render params (`fe0` = -1; `f23c`, `f238` and two other values = 1; colour white, centre and box zero). The emission volume comes from the description's volume fields, and three unnamed values are zeroed.
    /// Flag bit 12: the volume rises by the sea level (unless bit 14 or 15 is set) and spans the terrain, or the city side if bit 13 is set. An unnamed flag records whether a range of description values is non-zero (to 0.0001), and
    /// is then copied to another unnamed field.
    /// Flag bit 8 checks whether effects named "<name>_terrain" and "<name>_water" exist.
    pub fn set_description_impl(
        &self,
        this: &(impl ParticlesEffectVirtuals + ?Sized),
        desc: &Rc<FxParticlesDescription>,
    ) {
        let same = self.description.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, desc));
        if !same {
            desc.add_ref();
            let old = self.description.replace(Some(desc.clone()));
            if let Some(o) = old {
                o.release();
            }
        }
        self.st.borrow_mut().emission_suppressed = 0;
        let db = &desc.base;
        self.set_draw_mode(u32::from(db.byte_12c));
        self.set_texture(db.dword_128);
        this.set_primitive_pool_format(&self.primitive_pool);
        {
            let mut s = self.st.borrow_mut();
            let clamped = f64::from(if db.float_20 > 1e-6f32 { db.float_20 } else { 1e-6f32 });
            s.emission_rate = 1.0 / clamped;
            s.frame_counter = -1;
            // Stores the pair (1.0, 1.0) at the last two entries of `f21c` and at `f238`.
            s.float_params_21c[2] = 1.0;
            s.float_params_21c[3] = 1.0;
            s.param_type2_value = 1.0;
            s.param_type1_value = 1.0;
            s.color = [COLOR_WHITE.x, COLOR_WHITE.y, COLOR_WHITE.z];
            s.emitter_center = [0.0; 3];
            s.emitter_box = [0.0; 6];
            s.emission_volume = [db.float_5c, db.float_60, db.float_64, db.float_68, db.float_6c, db.float_70];
            s.velocity_offset = [0.0; 3];
        }
        let flags = db.qword_0;
        if (flags >> 12) & 1 != 0 {
            if (flags >> 14) & 1 == 0 && (flags >> 15) & 1 == 0 {
                let t = self.terrain.borrow().clone().expect("SetDescription: no terrain (+0x250)");
                let sea_level = t.get_sea_level();
                let mut s = self.st.borrow_mut();
                s.emission_volume[1] += sea_level;
                s.emission_volume[4] += sea_level;
            }
            if (flags >> 13) & 1 == 0 {
                let mut s = self.st.borrow_mut();
                s.emission_volume[0] = 0.0;
                s.emission_volume[3] = s.terrain_size_x;
                s.emission_volume[2] = 0.0;
                s.emission_volume[5] = s.terrain_size_z;
            } else {
                self.set_city_side_emission_volume(0);
            }
        }
        {
            let mut s = self.st.borrow_mut();
            let k = K_ZERO;
            let near = |v: f32| (v - k).abs() < 0.0001f32;
            let copy = if near(db.float_208) && near(db.float_20c) {
                let nonzero = !near(db.float_210);
                s.has_access_dir = u8::from(nonzero);
                nonzero
            } else {
                s.has_access_dir = 1;
                true
            };
            if copy {
                s.access_direction = [db.float_208, db.float_20c, db.float_210];
            }
        }
        if (db.qword_0 >> 8) & 1 == 0 {
            return;
        }
        let mgr = ctx().try_effects_manager().expect("SetDescription: SL::spEffectsManager is null");
        let end = db.string_1d0.iter().position(|&b| b == 0).unwrap_or(db.string_1d0.len());
        let name = String::from_utf8_lossy(&db.string_1d0[..end]).into_owned();
        let has_terrain = mgr.has_visual_effect(&format!("{name}_terrain"));
        self.st.borrow_mut().has_terrain_effect = u8::from(has_terrain);
        let has_water = mgr.has_visual_effect(&format!("{name}_water"));
        self.st.borrow_mut().has_water_effect = u8::from(has_water);
    }

    /// With flag bit 6 or 7 set, the model's bounds (from `GetBounds`) become the emission volume. With bit 7 set, its max y is set to its min y.
    pub fn set_model_impl(&self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        let f0 = self.desc().base.qword_0.trunc::<u8>();
        if f0 & 0x40 == 0 && (f0.cast_signed()) >= 0 {
            return;
        }
        let m = model.expect("SetModel: null model (the original calls through it)");
        let v = self.st.borrow().emission_volume;
        let mut bb = BoundingBox { min: Vector3::new(v[0], v[1], v[2]), max: Vector3::new(v[3], v[4], v[5]) };
        m.get_bounds(&mut bb);
        let mut s = self.st.borrow_mut();
        s.emission_volume = [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z];
        if (self.desc().base.qword_0.trunc::<u8>().cast_signed()) < 0 {
            s.emission_volume[4] = s.emission_volume[1];
        }
    }

    /// Converts the target into the source frame (inverse scale, transposed rotation), then into the effect frame, minus the ballistic drop of the frame velocity (`frame_velocity`) over the mean life (`mean_life_min` to
    /// `mean_life_max`), then normalises it.
    /// The effect rotation becomes the frame whose first column is that direction, with the second column the cross product with the horizontal normal. The kind byte gets `| 4` and the counter is bumped.
    /// The `distance_to_target` field is set to distance divided by mean speed (`mean_speed_min` to `mean_speed_max`) divided by mean life.
    pub fn set_target_impl(&self, target: &Vector3) {
        let d = self.desc();
        let db = &d.base;
        let mut s = self.st.borrow_mut();
        let src = &s.xf_source;
        let r = src.rot.rows;
        let v5 = target.x - src.trans_scale[0];
        let v7 = target.z - src.trans_scale[2];
        let v8 = target.y - src.trans_scale[1];
        let v9 = K_ONE;
        let inv_scale = v9 / src.trans_scale[3];
        let lx = v5 * inv_scale;
        let lz = inv_scale * v7;
        let ly = inv_scale * v8;
        let sy = r[2].y * lz + (lx * r[0].y + r[1].y * ly);
        let zx_part = r[0].z * lx;
        let xx_part = r[0].x * lx;
        let zy_part = r[1].z * ly + zx_part;
        let xy_part = r[1].x * ly + xx_part;
        let sz = r[2].z * lz + zy_part;
        let sx = r[2].x * lz + xy_part;
        let e = &s.xf_effect;
        let m = e.rot.rows;
        let ey = sy - e.trans_scale[1];
        let ez = sz - e.trans_scale[2];
        let ex = sx - e.trans_scale[0];
        let ey_rel = m[2].y * ez + (m[1].y * ey + m[0].y * ex);
        let mz_x = m[0].z * ex;
        let mx_x = m[0].x * ex;
        let mz_y = m[1].z * ey + mz_x;
        let mx_y = m[1].x * ey + mx_x;
        let dz_eff = m[2].z * ez + mz_y;
        let dx_eff = m[2].x * ez + mx_y;
        let mean_life = f32::midpoint(db.float_18, db.float_1c);
        let drop = mean_life * mean_life * 0.5;
        let mut vy = ey_rel - drop * s.frame_velocity[1];
        let wdrop_x = s.frame_velocity[0] * drop;
        let vz_adj = dz_eff - s.frame_velocity[2] * drop;
        let vx_adj = dx_eff - wdrop_x;
        let (mut vx, mut vz) = (vx_adj, vz_adj);
        let norm = (vx_adj * vx_adj + vy * vy + vz_adj * vz_adj).sqrt();
        if norm > 0.0 {
            let inv_norm = v9 / norm;
            vy *= inv_norm;
            (vx, vz) = (vx_adj * inv_norm, vz_adj * inv_norm);
        }
        let horiz = (vz * vz + 0.0 + vx * vx).sqrt();
        let (b_x, b_y, b_z, b_w, l20, l16);
        if horiz > 0.0 {
            let inv_horiz = v9 / horiz;
            let hx = vz * inv_horiz;
            let neg_hx = -hx;
            let zero_scale = 0.0 * inv_horiz;
            let hxz = inv_horiz * vx;
            let c_x = vz * zero_scale - vy * hxz;
            let dot = hx * vz + hxz * vx;
            let c_y = vy * neg_hx - vx * zero_scale;
            (b_x, b_y, b_z, b_w, l20, l16) = (c_x, neg_hx, dot, zero_scale, c_y, hxz);
        } else {
            (b_x, b_y, b_z, b_w, l20, l16) = (0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
        }
        s.xf_effect.rot.rows = [Vector3::new(vx, b_x, b_y), Vector3::new(vy, b_z, b_w), Vector3::new(vz, l20, l16)];
        s.xf_effect.flags |= 4;
        s.xf_effect.generation = s.xf_effect.generation.wrapping_add(1);
        s.float_params_21c[2] = norm / f32::midpoint(db.float_54, db.float_58) / mean_life;
    }
}

// ===================================================================== ParticlesEffect (R-O0-05b)

/// Ceiling used by `maintain_particles` and `inject_particles`, computed with a float rounding trick: `bits((0.5 + x) + 12582912.0) - 0x4b400000` (the float's bit pattern), minus one when that minus one, as an int, is exactly `x`.
fn ceil_magic(x: f32) -> u32 {
    let bits = ((0.5f32 + x) + 12_582_912.0f32).to_bits();
    let up = bits.wrapping_sub(0x4b40_0000);
    let down = bits.wrapping_add(0xb4bf_ffff);
    if x == down.cast_signed().to_f32_lossy() { down } else { up }
}

/// Looks up a curve at `t`, for per-particle processing and rate-curve emission. `n = size - 1` (u32). n == 0 gives the first value. Otherwise `x = n * t`, the floor (via [`floor_magic`]) gives the index, and a linear step to the next value is taken when the fraction is positive.
/// Indexing past the end panics.
fn curve_at(c: &[f32], t: f32) -> f32 {
    let n = (c.len().trunc::<u32>()).wrapping_sub(1);
    if n == 0 {
        return c[0];
    }
    let x = n.to_f32_lossy() * t;
    let i = floor_magic(x);
    let f = x - i.to_f32_lossy();
    let v = c[i as usize];
    if f > 0.0 { v + f * (c[i.wrapping_add(1) as usize] - v) } else { v }
}

/// The float at `off` of a `EffectsParticle` (age at 0x04, life at 0x08, position at 0x0c,
/// the effect's own fields from 0x1c on).
fn particle_f32(p: &EffectsParticle, off: usize) -> f32 {
    match off {
        0x04 => f32::from_bits(p.base.words_4[0]),
        0x08 => f32::from_bits(p.base.words_4[1]),
        0x0c => p.base.position_c.x,
        0x10 => p.base.position_c.y,
        0x14 => p.base.position_c.z,
        0x18 => f32::from_bits(p.base.word_18),
        0x1c..=0x40 => f32::from_bits(p.tail_words[(off - 0x1c) / 4]),
        _ => unreachable!("cSC4EffectsParticle +{off:#x}"),
    }
}

/// Converts a colour component to a byte for per-particle processing: `u = bits(v + 49152.0) - 0x47400000` (v * 256, rounded), then `u - (u >> 8)` (256 becomes 255), truncated.
fn color_byte(v: f32) -> u8 {
    let u = (v + 49_152.0f32).to_bits().wrapping_sub(0x4740_0000);
    u.wrapping_sub(u >> 8).trunc::<u8>()
}

/// A processed colour (r, g, b, alpha) packed as bytes in the same order.
fn argb8(c: [f32; 4]) -> [u8; 4] {
    [color_byte(c[0]), color_byte(c[1]), color_byte(c[2]), color_byte(c[3])]
}

fn put_f32(b: &mut [u8], off: usize, v: f32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Only exists in Avenue (cloud flicker fix, see `render_active_particles_impl`): the pool's used
/// counts cut back to the `quads` primitives written after the first `first_vertex` vertices, so
/// its Draw covers only them and no quad an earlier frame left in the reserved slots.
fn trim_pool_to_quads(pool: &mut PrimitivePool, first_vertex: u32, quads: u32) {
    pool.vertices_used = first_vertex.wrapping_add(quads.wrapping_mul(pool.vertices_per_prim));
    pool.indices_used = quads.wrapping_mul(pool.indices_per_prim);
}

impl ParticlesEffect {
    /// Stores the global effect params (`global_params`).
    pub fn set_global_params(&self, p: Option<Rc<GlobalEffectParams>>) {
        *self.global_params.borrow_mut() = p;
    }

    /// Sets the emission-suppressed flag (`emission_suppressed`) to 1.
    pub fn suppress_emission(&self) {
        self.st.borrow_mut().emission_suppressed = 1;
    }

    /// Setting the same pointer does nothing. Otherwise the new one is referenced and stored in `vertex_buffer_extension`, and the old one is released. The `Rc` clone and drop play the roles of the reference add and
    /// release, as in shutdown.
    pub fn set_vertex_buffer_extension(&self, p: Option<Rc<dyn Object>>) {
        let same = match (&*self.vertex_buffer_extension.borrow(), &p) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.vertex_buffer_extension.replace(p);
        drop(old);
    }

    /// Returns the box stored in `bounding_box` fields.
    pub fn bounding_box(&self) -> BoundingBox {
        let b = self.st.borrow().emitter_box;
        BoundingBox { min: Vector3::new(b[0], b[1], b[2]), max: Vector3::new(b[3], b[4], b[5]) }
    }

    /// The `GlobalEffectParams` in `global_params` (the original dereferences it unchecked).
    fn global(&self) -> GlobalEffectParams {
        *self.global_params.borrow().as_ref().expect("cSC4ParticlesEffect: no global params (+0x240)").as_ref()
    }

    /// Runs once per value of the context's frame counter (kept in `fe0`). With the description's flag byte at 0x12d == 1, the two billboard axes in `billboard_right` and `billboard_up` come from the direction (`direction`) crossed with the up vector. Both are unit; a too-short
    /// direction gives (0, 0, 1) and (1, 0, 0).
    /// Otherwise the axes are the camera's (the camera rotation of the object at the context's view).'
    pub fn prepare_for_rendering_impl(&self, dc: &dyn ParticlesDrawContext) {
        let frame = dc.f18();
        let d = self.desc();
        let db = &d.base;
        if frame == self.st.borrow().frame_counter {
            return;
        }
        self.st.borrow_mut().frame_counter = frame;
        let axes = if db.byte_12d == 1 {
            let (dir_x, dir_y, dir_z) = (db.float_44, db.float_3c, db.float_40);
            let ya = 0.0f32 * dir_y;
            let za = 0.0f32 * dir_z;
            let cx = za - dir_x;
            let cy = dir_x * 0.0 - ya;
            let cz = dir_y - za;
            let cx2 = cx * cx;
            let cz2 = cz * cz;
            let len = (cy * cy + cx2 + cz2).sqrt();
            if (if len < 0.0 { -len } else { len }) < 0.0001 {
                [0.0, 0.0, 1.0, 1.0, 0.0, 0.0]
            } else {
                let inv_len = K_ONE / len;
                let (ux, uy, uz) = (cx * inv_len, cy * inv_len, inv_len * cz);
                let v19 = uy * 0.0;
                let bx = uz - v19;
                let by = v19 - ux;
                let bz = ux * 0.0 - uz * 0.0;
                [ux, uy, uz, bx, bz, by]
            }
        } else {
            dc.camera_axes()
        };
        self.st.borrow_mut().camera_axes = axes;
    }

    /// The counter the top-up loop starts at: `count - n` wrapped, so the loop runs `n - count` times. `None` when there are already more particles than wanted (the original wraps and spins about 4 billion times).
    fn missing_particle_counter(count: u32, n: u32) -> Option<u32> {
        (count < n).then(|| count.wrapping_sub(n))
    }

    /// Adds `dt * emission_rate` to `emission_accumulator` (as a double). While that does not reach `next_burst_time`, nothing happens.
    /// Otherwise the count is brought up to the ceiling of the rate curve's first value: one `create_particle` per missing particle (the counter wraps when there are more). Live ones go to the add-particle hook, and the others to `destroy_particle`.
    pub fn maintain_particles(&self, this: &(impl ParticlesEffectVirtuals + ?Sized), dt: f32) {
        {
            let mut s = self.st.borrow_mut();
            let new_accum = f64::from(dt) * s.emission_rate + s.emission_accumulator;
            s.emission_accumulator = new_accum;
            if f64::from(s.next_burst_time) >= new_accum {
                return;
            }
        }
        let d = self.desc();
        let n = ceil_magic(d.base.floats_98[0]);
        let count = self.sim.particle_count.get().cast_unsigned();
        if count == n {
            return;
        }
        let Some(mut k) = Self::missing_particle_counter(count, n) else {
            return;
        };
        loop {
            if let Some(p) = this.create_particle() {
                if p.base.alive != 0 {
                    crate::particle_system::simulator_add_particle(&self.sim, p);
                } else {
                    this.destroy_particle(Some(p));
                }
            }
            k = k.wrapping_add(1);
            if k == 0 {
                break;
            }
        }
    }

    /// The fate of a new particle in InjectParticles/AddRateCurveParticles: none for a null
    /// one; a live one that UpdateParticlePhysics(age) keeps goes to `AddParticle` (after
    /// `LaunchTimeZeroEffects` with flag bit 31), every other one to `DestroyParticle`.
    fn emit_one(&self, this: &(impl ParticlesEffectVirtuals + ?Sized), age: f32, launch: bool) {
        if let Some(mut p) = this.create_particle() {
            if p.base.alive != 0 && this.update_particle_physics(&mut p, age) {
                if launch {
                    self.launch_time_zero_effects(&p);
                }
                crate::particle_system::simulator_add_particle(&self.sim, p);
            } else {
                this.destroy_particle(Some(p));
            }
        }
    }

    /// Adds `dt * emission_rate` to `emission_accumulator`. Every burst passed (`next_burst_time`) emits the ceiling of the rate curve's first value, scaled by `burst_scale` * `burst_factor` * the global base value. This happens only when the value is above 20 and bit 0 of the description's flags is clear, and only when the burst's age
    /// ((`emission_accumulator` - `next_burst_time`) * 32) is below the description's burst length.
    /// After the description's burst count, the effect stops with transition 0.
    /// A gap (`gap_min` >= 0) draws a value from `[gap_min, gap_max)` using the effect's random generator, subtracts it from `emission_accumulator` and, if that falls behind `next_burst_time`, waits the remainder in `wait_remaining`.
    pub fn inject_particles(&self, this: &(impl ParticlesEffectVirtuals + ?Sized), dt: f32) {
        let (mut accum, mut burst_time) = {
            let mut s = self.st.borrow_mut();
            let accum = f64::from(dt) * s.emission_rate + s.emission_accumulator;
            s.emission_accumulator = accum;
            (accum, f64::from(s.next_burst_time))
        };
        if burst_time >= accum {
            return;
        }
        let d = self.desc();
        let db = &d.base;
        let mut rate = db.floats_98[0];
        if rate > 20.0 && db.qword_10 & 1 == 0 {
            let s = self.st.borrow();
            rate *= s.param_type2_value * s.float_params_21c[0] * self.global().rate_scale;
        }
        let n = ceil_magic(rate);
        if !(accum > burst_time) {
            return;
        }
        let launch = (db.qword_0.trunc::<u32>().cast_signed()) < 0;
        loop {
            let emit_amount = (f64::from(db.float_20) * (accum - burst_time)).to_f32_lossy();
            if db.float_1c > emit_amount && n != 0 {
                let mut k = n;
                loop {
                    self.emit_one(this, emit_amount, launch);
                    k = k.wrapping_sub(1);
                    if k == 0 {
                        break;
                    }
                }
            }
            let emitted = {
                let mut s = self.st.borrow_mut();
                s.next_burst_time = s.next_burst_time.wrapping_add(1);
                s.next_burst_time
            };
            if db.dword_24.wrapping_sub(1) < emitted {
                this.stop_effect(VisualEffectTransitionType(0));
                return;
            }
            let gap_min = db.float_34;
            if gap_min >= 0.0 {
                let r = PARTICLES_EFFECT_RANDOM
                    .lock()
                    .unwrap()
                    .random_double_range_uniform(f64::from(gap_min), f64::from(db.float_38));
                let r = r.to_f32_lossy();
                let mut s = self.st.borrow_mut();
                accum = s.emission_accumulator - f64::from(r) * s.emission_rate;
                s.emission_accumulator = accum;
                let pos = f64::from(s.next_burst_time);
                if pos > accum {
                    s.wait_remaining = (f64::from(db.float_20) * (pos - accum)).to_f32_lossy();
                    s.emission_accumulator = pos;
                    return;
                }
            } else {
                accum = self.st.borrow().emission_accumulator;
            }
            burst_time = f64::from(self.st.borrow().next_burst_time);
            if !(accum > burst_time) {
                return;
            }
        }
    }

    /// Integrates the emission rate in steps of at most 1/15 s, scaled by the effect scale (squared or cubed per flag bits 19/20/21).
    /// Each step advances the cycle phase. Crossing a whole cycle stops the effect (`Stop(0)`) unless looping (bit 3, where the phase wraps to cycles - 1e-6), or unless a gap is set, in which case the step is cut at the cycle and a random gap in [min, max) follows every step from then on.
    /// The count is the floor of rate * step * curve(cycle fraction) plus the carried remainder, which is kept for next time. Particles are spread over the step, the first one aged by the time left.
    pub fn add_rate_curve_particles(&self, this: &(impl ParticlesEffectVirtuals + ?Sized), dt: f32) {
        let d = self.desc();
        let db = &d.base;
        let mut rem = dt;
        let (mut rate, scale) = {
            let s = self.st.borrow();
            (s.param_type2_value * s.float_params_21c[0] * self.global().rate_scale, s.xf_effect.trans_scale[3])
        };
        let flags = db.qword_0.trunc::<u32>();
        if flags & 0x8_0000 != 0 {
            rate *= scale;
        } else if flags & 0x10_0000 != 0 {
            rate *= scale * scale;
        } else if flags & 0x20_0000 != 0 {
            rate *= scale * scale * scale;
        }
        let launch = (db.qword_0.trunc::<u32>().cast_signed()) < 0;
        let mut gap = false;
        loop {
            let c = 0.066_666_67f32;
            let mut step = if c < rem { c } else { rem };
            let (mut f178, mut f180) = {
                let mut s = self.st.borrow_mut();
                let phase = s.emission_rate * f64::from(step) + s.emission_accumulator;
                s.emission_accumulator = phase;
                (phase, s.next_burst_time)
            };
            let cycle = f180.wrapping_add(1);
            let cycle_f = f64::from(cycle);
            if f178 > cycle_f {
                self.st.borrow_mut().next_burst_time = cycle;
                if db.dword_24 != 0 && cycle == db.dword_24 {
                    if db.qword_0.trunc::<u8>() & 8 == 0 {
                        this.stop_effect(VisualEffectTransitionType(0));
                        return;
                    }
                    let mut s = self.st.borrow_mut();
                    s.next_burst_time = f180;
                    f178 = f64::from(db.dword_24) + -1e-6;
                    s.emission_accumulator = f178;
                } else if !(db.float_34 >= 0.0) {
                    f180 = cycle;
                } else {
                    let overshoot = f64::from(db.float_20) * (f178 - cycle_f);
                    step = (f64::from(step) - overshoot).to_f32_lossy();
                    self.st.borrow_mut().emission_accumulator = cycle_f;
                    f178 = cycle_f;
                    f180 = cycle;
                    gap = true;
                }
            }
            let emit_rate = rate * step;
            let t = (f178 - f64::from(f180)).to_f32_lossy();
            let curve = curve_at(&db.floats_98, t);
            let count_f = emit_rate * curve + self.st.borrow().carried_fraction;
            let k = floor_magic(count_f);
            let count_float = k.cast_signed().to_f32_lossy();
            self.st.borrow_mut().carried_fraction = count_f - count_float;
            if k.cast_signed() > 0 {
                let per = step / count_float;
                let mut age = rem;
                for _ in 0..k {
                    self.emit_one(this, age, launch);
                    age -= per;
                }
            }
            rem -= step;
            if gap {
                let r = PARTICLES_EFFECT_RANDOM
                    .lock()
                    .unwrap()
                    .random_double_range_uniform(f64::from(db.float_34), f64::from(db.float_38));
                rem -= r.to_f32_lossy();
                if 0.0 > rem {
                    self.st.borrow_mut().wait_remaining = -rem;
                    return;
                }
            }
            if !(rem > 0.0) {
                return;
            }
        }
    }

    /// Emits nothing during a delayed stop: a pending gap consumes the frame's dt first, and only the overshoot is emitted.
    /// dt is capped at the description's duration minus 0.01 when that duration is positive.
    /// Flag bit 2 maintains particles, bit 1 injects them, otherwise the rate curve adds them.
    pub fn generate_new_particles_impl(&self, this: &(impl ParticlesEffectVirtuals + ?Sized)) {
        if self.sim.in_delayed_stop.get() {
            return;
        }
        let mut dt = {
            let mut s = self.st.borrow_mut();
            let mut dt = s.frame_dt;
            let pending = s.wait_remaining;
            if pending > 0.0 {
                let remaining = pending - dt;
                s.wait_remaining = remaining;
                if remaining > 0.0 {
                    return;
                }
                dt = -remaining;
            }
            dt
        };
        let d = self.desc();
        let duration = d.base.float_28;
        if duration > 0.0 {
            let max_dt = f64::from(duration) + -0.01;
            if f64::from(dt) > max_dt {
                dt = max_dt.to_f32_lossy();
            }
        }
        let f = d.base.qword_0;
        if f & 4 != 0 {
            self.maintain_particles(this, dt);
        } else if f & 2 != 0 {
            self.inject_particles(this, dt);
        } else {
            self.add_rate_curve_particles(this, dt);
        }
    }

    /// For each live particle, triggers the leading timed effects whose time is 0, at the particle's position.
    pub fn launch_time_zero_effects(&self, p: &EffectsParticle) {
        if p.base.alive == 0 {
            return;
        }
        let d = self.desc();
        let list = &d.base.timed_effects;
        let n = list.len().trunc::<i32>();
        if n > 0 && timed_effect_fields(&list[0]).1 == 0.0 {
            let mut i = 0usize;
            loop {
                let (name, _) = timed_effect_fields(&list[i]);
                self.trigger_effect(name, &p.base.position_c);
                i += 1;
                if i.trunc::<i32>() >= n {
                    return;
                }
                if timed_effect_fields(&list[i]).1 != 0.0 {
                    return;
                }
            }
        }
    }

    /// Shared body of both process-particle variants: computes the colour (curve over n steps), alpha, sizes and spin from the description's curves at age / life.
    /// The position is twisted about the effect's y axis, wiggled, and taken through the source transform when it has one.
    /// The two half-axes are stretched along the velocity, sized and spun, and the corner is computed. The emitter box grows to include the position. Returns colour and alpha as floats.
    /// `d` is the effect's description: the render loops read it once for all their particles, since nothing they
    /// call changes it.
    fn process_particle_core(
        &self,
        d: &FxParticlesDescription,
        p: &EffectsParticle,
        n: i32,
        out_pos: &mut Vector3,
        out_axis_a: &mut Vector3,
        out_axis_b: &mut Vector3,
    ) -> [f32; 4] {
        let db = &d.base;
        let pf = |o| particle_f32(p, o);
        let t = pf(0x04) / pf(0x08);
        let (red, green, blue) = if n == 0 {
            let c = db.vectors_b0[0];
            (c.x, c.y, c.z)
        } else {
            let phase_f = n.cast_unsigned().to_f32_lossy() * t;
            let i = floor_magic(phase_f);
            let frac = phase_f - i.to_f32_lossy();
            if frac > 0.0 {
                let inv_frac = 1.0 - frac;
                let (c0, c1) = (db.vectors_b0[i as usize], db.vectors_b0[i.wrapping_add(1) as usize]);
                let mix_r = c0.x * inv_frac;
                let mix_g = c0.y * inv_frac;
                let mix_b = inv_frac * c0.z;
                (c1.x * frac + mix_r, c1.y * frac + mix_g, frac * c1.z + mix_b)
            } else {
                let c = db.vectors_b0[i as usize];
                (c.x, c.y, c.z)
            }
        };
        let scale_r = red * pf(0x38);
        let scale_g = green * pf(0x3c);
        let scale_b = blue * pf(0x40);
        let s = self.st.borrow();
        let size_curve = curve_at(&db.floats_c8, t);
        let alpha = pf(0x34) * size_curve * s.float_params_21c[3];
        let spin_curve = curve_at(&db.floats_f8, t);
        let width_curve = curve_at(&db.floats_e0, t);
        let alpha_curve = curve_at(&db.floats_110, t);
        let size_val = pf(0x30) * alpha_curve + db.float_80;
        let (mut x, mut y, mut z) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
        let twist = db.float_15c;
        if !(twist == 0.0) {
            let tr = s.xf_effect.trans_scale;
            let (tr_x, tr_z) = (tr[0], tr[2]);
            let rel_x = x - tr_x;
            let rel_y = y - tr[1];
            let rel_z = z - tr_z;
            let (sn, cs) = sincosf(twist * rel_y);
            x = rel_x * cs - rel_z * sn + tr_x;
            let rel_mix = rel_x * sn;
            z = rel_z * cs + rel_mix + tr_z;
        }
        if !db.wiggles.is_empty() {
            let wiggle_phase = (f64::from(db.float_20) * s.emission_accumulator).to_f32_lossy();
            let (wig_x, wig_y, wig_z) = (x, y, z);
            let (mut acc_x, mut acc_y, mut acc_z) = (x, y, z);
            for w in &db.wiggles {
                let v89 =
                    sinf(w.vector_4.x * wig_x + w.vector_4.y * wig_y + w.vector_4.z * wig_z + w.value_0 * wiggle_phase);
                acc_x += w.vector_10.x * v89;
                acc_y += w.vector_10.y * v89;
                acc_z += v89 * w.vector_10.z;
            }
            (x, y, z) = (acc_x, acc_y, acc_z);
        }
        let spin_val = pf(0x2c) * spin_curve;
        let spin_base = pf(0x28) * width_curve;
        let fc = s.camera_axes;
        *out_axis_a = Vector3::new(fc[3], fc[4], fc[5]);
        *out_axis_b = Vector3::new(fc[0], fc[1], fc[2]);
        if db.float_134 != 0.0 {
            let (rot_a, rot_b, rot_c) = (fc[0], fc[1], fc[2]);
            let (rot_d, rot_e, axis_bz) = (pf(0x1c), pf(0x20), pf(0x24));
            let axis_ax = fc[3] * rot_d;
            let axis_ay = fc[0] * rot_d;
            let axis_az = fc[1] * rot_e;
            let axis_bx = fc[4] * rot_e + axis_ax;
            let axis_by = axis_az + axis_ay;
            let stretch = fc[2] * axis_bz;
            let vel_len = fc[5] * axis_bz + axis_bx;
            let vel_x = stretch + axis_by;
            let vel_y = (vel_len * vel_len + vel_x * vel_x).sqrt();
            let vel_z = 1.0 / vel_y;
            let scaled_vx = vel_len * vel_z;
            let scaled_vy = vel_x * vel_z;
            let (scaled_vz, half_len, a5z) = (out_axis_a.x, out_axis_a.y, out_axis_a.z);
            let stretch_a = scaled_vy * rot_a + scaled_vz * scaled_vx;
            let stretch_b = scaled_vy * rot_b + half_len * scaled_vx;
            let corner_base = scaled_vy * rot_c + scaled_vx * a5z;
            let dir_x = rot_a * scaled_vx - scaled_vz * scaled_vy;
            let dir_y = rot_b * scaled_vx - half_len * scaled_vy;
            let dir_z = scaled_vx * rot_c - scaled_vy * a5z;
            *out_axis_b = Vector3::new(dir_x, dir_y, dir_z);
            *out_axis_a = Vector3::new(stretch_a, stretch_b, corner_base);
            let dir_len = db.float_134;
            if vel_y > dir_len {
                let inv_len = vel_y / dir_len;
                *out_axis_a = Vector3::new(stretch_a * inv_len, stretch_b * inv_len, corner_base * inv_len);
            }
        }
        let g44 = self.global().size_cap;
        let unit_x = if g44 < spin_base { g44 } else { spin_base };
        *out_axis_a = Vector3::new(out_axis_a.x * unit_x, out_axis_a.y * unit_x, out_axis_a.z * unit_x);
        let unit_y = spin_val * unit_x;
        *out_axis_b = Vector3::new(out_axis_b.x * unit_y, out_axis_b.y * unit_y, unit_y * out_axis_b.z);
        if size_val != 0.0 {
            let (sn, cs) = sincosf(size_val * TWO_PI);
            let (unit_z, spin_ang, spin_cos) = (out_axis_b.x, out_axis_b.y, out_axis_b.z);
            let (spin_sin, spin_w, a5z) = (out_axis_a.x, out_axis_a.y, out_axis_a.z);
            let quad_x = cs * spin_sin - unit_z * sn;
            let quad_y = cs * spin_w - spin_ang * sn;
            let quad_z = cs * a5z - spin_cos * sn;
            let quad_ax = spin_sin * sn + unit_z * cs;
            let quad_ay = spin_w * sn + spin_ang * cs;
            let quad_az = sn * a5z + spin_cos * cs;
            *out_axis_b = Vector3::new(quad_ax, quad_ay, quad_az);
            *out_axis_a = Vector3::new(quad_x, quad_y, quad_z);
        }
        let xs = &s.xf_source;
        if xs.flags != 0 {
            let r = xs.rot.rows;
            let quad_bx = r[0].x * x;
            let quad_by = r[0].y * y + quad_bx;
            let quad_bz = r[0].z * z + quad_by;
            let box_min = r[1].x * x + r[1].y * y + r[1].z * z;
            let box_max = x * r[2].x + y * r[2].y + z * r[2].z;
            let box_pad = xs.trans_scale[3];
            x = quad_bz * box_pad + xs.trans_scale[0];
            y = box_min * box_pad + xs.trans_scale[1];
            z = box_max * box_pad + xs.trans_scale[2];
            *out_axis_a = Vector3::new(out_axis_a.x * box_pad, out_axis_a.y * box_pad, box_pad * out_axis_a.z);
            *out_axis_b = Vector3::new(out_axis_b.x * box_pad, out_axis_b.y * box_pad, box_pad * out_axis_b.z);
        }
        let ext_x = f32::midpoint(out_axis_b.x, out_axis_a.x);
        let ext_y = f32::midpoint(out_axis_b.y, out_axis_a.y);
        let ext_z = f32::midpoint(out_axis_b.z, out_axis_a.z);
        *out_pos = Vector3::new(x - ext_x, y - ext_y, z - ext_z);
        drop(s);
        let mut s = self.st.borrow_mut();
        let b = &mut s.emitter_box;
        if b[0] > b[3] {
            *b = [x, y, z, x, y, z];
        } else {
            b[3] = if b[3] > x { b[3] } else { x };
            b[0] = if b[0] < x { b[0] } else { x };
            b[4] = if b[4] > y { b[4] } else { y };
            b[1] = if b[1] < y { b[1] } else { y };
            b[5] = if b[5] > z { b[5] } else { z };
            b[2] = if b[2] < z { b[2] } else { z };
        }
        [scale_r, scale_g, scale_b, alpha]
    }

    /// Runs [`Self::process_particle_core`] and packs the colour as bytes (r, g, b, alpha).
    pub fn process_particle_argb8(
        &self,
        p: &EffectsParticle,
        n: i32,
        out_pos: &mut Vector3,
        out_axis_a: &mut Vector3,
        out_axis_b: &mut Vector3,
        out_argb: &mut [u8; 4],
    ) {
        *out_argb = argb8(self.process_particle_core(&self.desc(), p, n, out_pos, out_axis_a, out_axis_b));
    }

    /// Runs [`Self::process_particle_core`] and returns the colour as four floats (r, g, b, alpha).
    pub fn process_particle_argb32(
        &self,
        p: &EffectsParticle,
        n: i32,
        out_pos: &mut Vector3,
        out_axis_a: &mut Vector3,
        out_axis_b: &mut Vector3,
        out_color: &mut [f32; 4],
    ) {
        *out_color = self.process_particle_core(&self.desc(), p, n, out_pos, out_axis_a, out_axis_b);
    }

    /// Does nothing without a texture. Otherwise resets the emitter box to empty, restarts the pool with room for every particle, and writes a 0x60-byte `V3F_C4UB_T2F` quad for each particle with non-zero alpha. Texture coordinates are left alone.
    /// Quad corners: position + half-axis 1 + half-axis 2, position, position + half-axis 2, and position + both half-axes. If any vertices were written, binds the texture and draws the pool. A non-empty box then grows by the size curve's first value on every side.
    pub fn render_active_particles_impl(&self, dc: &dyn ParticlesDrawContext) {
        let tex = self.st.borrow().texture_id;
        if tex == 0 {
            return;
        }
        self.st.borrow_mut().emitter_box = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let z = K_ZERO;
        let mut l80 = Vector3::new(z, z, z);
        let mut l64 = Vector3::new(z, z, z);
        let mut l96 = Vector3::new(z, z, z);
        let d = self.desc();
        let mut pool = self.primitive_pool.borrow_mut();
        pool.restart_arrays();
        let count = self.sim.particle_count.get().cast_unsigned();
        let used = pool.vertices_used();
        pool.get_prim_vertices(count);
        let mut off = pool.stride.wrapping_mul(used) as usize;
        pool.get_prim_indices(count);
        let n = (d.base.vectors_b0.len().trunc::<i32>()).wrapping_sub(1);
        let particles = self.sim.particles.borrow();
        let mut written = 0u32;
        for p in particles.iter() {
            let l84 = argb8(self.process_particle_core(&d, p, n, &mut l80, &mut l64, &mut l96));
            if l84[3] != 0 {
                written += 1;
                let c = u32::from_le_bytes(l84);
                let v = &mut pool.vertices[off..off + 0x60];
                put_f32(v, 0x00, l80.x + l64.x);
                put_f32(v, 0x04, l80.y + l64.y);
                put_f32(v, 0x08, l80.z + l64.z);
                v[0x0c..0x10].copy_from_slice(&c.to_le_bytes());
                put_f32(v, 0x18, l80.x);
                put_f32(v, 0x1c, l80.y);
                put_f32(v, 0x20, l80.z);
                v[0x24..0x28].copy_from_slice(&c.to_le_bytes());
                let (far_x, far_y, far_z) = (l80.x + l96.x, l80.y + l96.y, l80.z + l96.z);
                put_f32(v, 0x30, far_x);
                put_f32(v, 0x34, far_y);
                put_f32(v, 0x38, far_z);
                v[0x3c..0x40].copy_from_slice(&c.to_le_bytes());
                put_f32(v, 0x48, far_x + l64.x);
                put_f32(v, 0x4c, far_y + l64.y);
                put_f32(v, 0x50, far_z + l64.z);
                v[0x54..0x58].copy_from_slice(&c.to_le_bytes());
                off += 0x60;
            }
        }
        drop(particles);
        if pool.vertices_used() != 0 {
            dc.set_texture(tex, 0);
            // Deliberate divergence (cloud flicker fix): quads are reserved per particle, but zero-alpha particles are skipped while the draw covers every reserved quad. Each skipped particle therefore leaves a stale quad from an earlier frame, and fading puffs, which are zero-alpha at their curve ends, were redrawn at varying counts each frame.
            // The vertex-buffer path, which writes every particle, is not offered by this driver, so this path is the live one. Only quads written this frame are drawn.
            trim_pool_to_quads(&mut pool, used, written);
            if pool.vertices_used() != used {
                dc.draw_primitive_pool(&mut pool);
            }
        }
        drop(pool);
        let mut s = self.st.borrow_mut();
        let (size_x, size_y) = (s.emitter_box[0], s.emitter_box[3]);
        if !(size_x > size_y) {
            let size_z = d.base.floats_e0[0];
            s.emitter_box[0] = size_x - size_z;
            s.emitter_box[1] -= size_z;
            s.emitter_box[2] -= size_z;
            s.emitter_box[3] = size_y + size_z;
            s.emitter_box[4] += size_z;
            s.emitter_box[5] += size_z;
        }
    }
}

// ======================================================== R-O0-05c: physics, VB render, emit

/// The interface ID (164464377) that the driver's interface answers for the vertex-buffer extension.
pub const IID_GZ_GDRIVER_VERTEX_BUFFER_EXTENSION: u32 = 0x09cd_86f9;

/// The vertex-buffer extension slots used by the vertex-buffer render path. The held pointer here is the base unknown interface, and the slots are reached by querying for the extension by its ID.
pub trait ParticlesVertexBufferExtension {
    /// The capacity of buffer `name`, in vertices.
    fn max_vertices(&self, name: u32) -> u32;
    /// Maps `count` vertices of `name`; false is the null pointer.
    fn get_vertices(&self, name: u32, count: u32) -> bool;
    /// Unmaps `name`. Unlike the original game, which writes into the mapped memory,
    /// the bytes written since the buffer was mapped are handed over here.
    fn release_vertices(&self, name: u32, written_bytes: &[u8]);
    /// Draws `count` indices from `first` over the vertices mapped earlier
    /// (`data`) and `bytes`.
    fn draw_indexed(&self, name: u32, first: u32, count: u32, indices: &[u16], vertex_bytes: &[u8], bytes: u32);
}

framework::interface_id!(dyn ParticlesVertexBufferExtension = IID_GZ_GDRIVER_VERTEX_BUFFER_EXTENSION);

/// Always false: the GL driver has no fast ATI path.
fn is_fast_ati_card() -> bool {
    false
}

/// Vertex size for format 0x242 (XYZ, diffuse, two texture coordinate sets) is 32 bytes. On a fast ATI card it is 48 bytes.
fn fvf_size_0x242(fast_ati: bool) -> u32 {
    if fast_ati { 48 } else { 32 }
}

/// Occupant types that stop a particle in the building collision test.
const BUILDING_COLLISION_TYPES: [u32; 2] = [0xa823_821e, 0x2781_28a0];

/// Step size for the extra physics integration: 1/15 s.
const EXTRA_PHYSICS_STEP: f32 = 0.066_666_67;

fn pvel(p: &EffectsParticle) -> [f32; 3] {
    [f32::from_bits(p.tail_words[0]), f32::from_bits(p.tail_words[1]), f32::from_bits(p.tail_words[2])]
}
fn set_pvel(p: &mut EffectsParticle, v: [f32; 3]) {
    p.tail_words[0] = v[0].to_bits();
    p.tail_words[1] = v[1].to_bits();
    p.tail_words[2] = v[2].to_bits();
}
fn set_age(p: &mut EffectsParticle, v: f32) {
    p.base.words_4[0] = v.to_bits();
}
fn life(p: &EffectsParticle) -> f32 {
    f32::from_bits(p.base.words_4[1])
}

impl ParticlesEffect {
    /// Sets up the primitive pool with quads (4 vertices, 6 indices, format 10). Texture-coordinate init is vertically flipped for flag bit 30, horizontally flipped for bit 29, and plain otherwise. The index init is a triangle list.
    pub fn set_primitive_pool_format_impl(&self, pool: &RefCell<PrimitivePool>) {
        let f = self.desc().base.qword_0.trunc::<u32>();
        let init: fn(&mut [u8], u32, u32) = if f & 0x4000_0000 == 0 {
            if f & 0x2000_0000 == 0 {
                PrimitivePool::quad_vertex_init_v3f_c4ub_t2f
            } else {
                PrimitivePool::h_flip_quad_vertex_init_v3f_c4ub_t2f
            }
        } else {
            PrimitivePool::v_flip_quad_vertex_init_v3f_c4ub_t2f
        };
        pool.borrow_mut().set_format(0, 4, 6, 10, Some(init), Some(PrimitivePool::quad_tri_list_index_init));
    }

    /// If any extra-physics flag bit is set, uses the extra physics update.
    /// Otherwise advances age by dt; a particle at end of life dies (returns false). Velocity gets the frame velocity times dt, with drag factor 1 - drag * dt. Position moves by the mean of the old and new velocities times dt.
    pub fn update_particle_physics_impl(&self, p: &mut EffectsParticle, dt: f32) -> bool {
        let d = self.desc();
        if EXTRA_PHYSICS_FLAGS & d.base.qword_0 != 0 {
            return self.update_particle_physics_extra(p, dt);
        }
        let new_age = p.age() + dt;
        set_age(p, new_age);
        if !(new_age >= life(p)) {
            let [vx, vy, vz] = pvel(p);
            let f194 = self.st.borrow().frame_velocity;
            let fx = f194[0] * dt;
            let fy = f194[1] * dt;
            let fz = f194[2] * dt;
            let mvx = fx + vx;
            let mvy = fy + vy;
            let mvz = fz + vz;
            let drag_k = 1.0f32 - d.base.float_158 * dt;
            let nvx = mvx * drag_k;
            let nvy = mvy * drag_k;
            let nvz = drag_k * mvz;
            set_pvel(p, [nvx, nvy, nvz]);
            let sum_x = nvx + vx;
            let sum_y = nvy + vy;
            let sum_z = nvz + vz;
            let half = dt * 0.5;
            let dxp = sum_x * half;
            let dyp = sum_y * half;
            let dzp = half * sum_z;
            p.base.position_c.x += dxp;
            p.base.position_c.y += dyp;
            p.base.position_c.z += dzp;
            return true;
        }
        p.base.alive = 0;
        false
    }

    /// Advances age by dt; a particle at end of life dies.
    /// Otherwise dt is taken in steps of at most 1/15 s. Each step moves the particle (tractor force for flag bit 28, plain velocity otherwise), applies the frame velocity, applies an attractor pull for bit 27 (unit direction to the attractor times the curve at distance / attractor range, clamped to 1), and applies drag for the remaining dt.
    /// The position then goes through the source transform. Inside the terrain, terrain forces apply for bits 8/10 (false kills). Outside, bit 11 kills. After the last step, the building collision test runs if the particle's flag bit 0 is set. The result is whether the particle lives.
    pub fn update_particle_physics_extra(&self, p: &mut EffectsParticle, dt: f32) -> bool {
        let new_age = p.age() + dt;
        set_age(p, new_age);
        if !(new_age >= life(p)) {
            let mut x1 = dt;
            loop {
                let step = if EXTRA_PHYSICS_STEP < x1 { EXTRA_PHYSICS_STEP } else { x1 };
                let d = self.desc();
                let db = &d.base;
                let (vel_x, vel_y, vel_z);
                if (db.qword_0 >> 24).trunc::<u8>() & 0x10 == 0 {
                    [vel_x, vel_y, vel_z] = pvel(p);
                    let scaled_x = step * vel_x;
                    let scaled_y = step * vel_y;
                    let scaled_z = step * vel_z;
                    p.base.position_c.x += scaled_x;
                    p.base.position_c.y += scaled_y;
                    p.base.position_c.z += scaled_z;
                } else {
                    self.apply_tractor_force(p, step);
                    [vel_x, vel_y, vel_z] = pvel(p);
                }
                let (f194, f1d0) = {
                    let s = self.st.borrow();
                    (s.frame_velocity, s.attractor_pos)
                };
                let mut nvx = f194[0] * step + vel_x;
                let mut nvy = f194[1] * step + vel_y;
                let mut nvz = f194[2] * step + vel_z;
                set_pvel(p, [nvx, nvy, nvz]);
                let (pos_x, pos_y, pos_z) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
                if (db.qword_0 >> 24).trunc::<u8>() & 8 != 0 {
                    let to_x = f1d0[0] - pos_x;
                    let to_z = f1d0[2] - pos_z;
                    let to_y = f1d0[1] - pos_y;
                    let to_x_sq = to_x * to_x;
                    let to_z_sq = to_z * to_z;
                    let dist_sq = to_z_sq + (to_x_sq + to_y * to_y);
                    if dist_sq > 0.0 {
                        let dist = dist_sq.sqrt();
                        let inv_dist = K_ONE / dist;
                        let ux = to_x * inv_dist;
                        let uy = to_y * inv_dist;
                        let uz = to_z * inv_dist;
                        let ratio = dist / db.float_238;
                        let pull = curve_at(&db.floats_220, if 1.0f32 < ratio { 1.0 } else { ratio });
                        let pull_x = ux * pull;
                        let pull_y = uy * pull;
                        let pull_z = uz * pull;
                        nvx += pull_x;
                        nvy += pull_y;
                        nvz += pull_z;
                        set_pvel(p, [nvx, nvy, nvz]);
                    }
                }
                let damp = 1.0f32 - db.float_158 * x1;
                set_pvel(p, [nvx * damp, nvy * damp, damp * nvz]);
                let (r, t) = {
                    let s = self.st.borrow();
                    (s.xf_source.rot.rows, s.xf_source.trans_scale)
                };
                let src_x = r[0].x * pos_x + r[0].y * pos_y + r[0].z * pos_z;
                let src_y = r[1].x * pos_x + r[1].y * pos_y + r[1].z * pos_z;
                let src_z = pos_x * r[2].x + pos_y * r[2].y + pos_z * r[2].z;
                let tx = t[3];
                let ty = src_x * tx;
                let tz = src_y * tx;
                let out_x = src_z * tx;
                let out_y = ty + t[0];
                let l56 = Vector3::new(out_y, tz + t[1], out_x + t[2]);
                let out_z = l56.z;
                let (f258, f25c) = {
                    let s = self.st.borrow();
                    (s.terrain_size_x, s.terrain_size_z)
                };
                let f1 = (db.qword_0 >> 8).trunc::<u8>();
                if out_y > 0.0 && out_z > 0.0 && f258 > out_y && f25c > out_z {
                    if f1 & 5 != 0 && !self.apply_terrain_forces(p, &l56, step) {
                        break;
                    }
                } else if f1 & 8 != 0 {
                    break;
                }
                x1 -= step;
                if !(x1 > 0.0) {
                    if db.qword_8 & 1 != 0 {
                        self.test_building_collision(p);
                    }
                    return p.base.alive != 0;
                }
            }
        }
        p.base.alive = 0;
        false
    }

    /// Applies the tractor curve. Uses the last tractor point whose time is not past the particle's age. Past its end time (the particle's life when zero), the particle just moves.
    /// Otherwise the point and its tangent go through the effect transform (y = sea level for flag bit 15), and the particle follows a Hermite curve from where it is to the point over the time left. If the distance exceeds the stretch limit times that time, the time is stretched and the age pulled back to the point's time.
    /// Unlike the original game, when no point is at or before the age, this is handled without panicking.
    pub fn apply_tractor_force(&self, p: &mut EffectsParticle, x1: f32) {
        let d = self.desc();
        let db = &d.base;
        let v3 = p.age();
        let mut i = db.tractor_points.len();
        let mut v5;
        loop {
            i -= 1;
            v5 = db.tractor_points[i].unknown_f32_18;
            if !(v5 > v3) {
                break;
            }
        }
        let tp = &db.tractor_points[i];
        let mut v6 = tp.scale;
        if v6 == 0.0 {
            v6 = life(p);
        } else if v3 > v6 {
            let v = pvel(p);
            let v8 = v[0] * x1;
            let v9 = v[1] * x1;
            let v10 = x1 * v[2];
            p.base.position_c.x += v8;
            p.base.position_c.y += v9;
            p.base.position_c.z += v10;
            return;
        }
        let (v11, v12, v13) = (tp.position.x, tp.position.y, tp.position.z);
        let (v14, v15, v16) = (tp.tangent.x, tp.tangent.y, tp.tangent.z);
        let (xe, sea, ty_s) = {
            let s = self.st.borrow();
            (s.xf_effect.clone(), s.sea_level, s.xf_source.trans_scale[1])
        };
        let r = xe.rot.rows;
        let (v17, v18, v19) = (r[0].x, r[0].y, r[0].z);
        let (v20, v35, v38) = (r[1].x, r[1].y, r[1].z);
        let (v21, v24, v28) = (r[2].x, r[2].y, r[2].z);
        let v22 = v21 * v11;
        let v23 = v17 * v11;
        let v25 = v18 * v12;
        let v26 = v24 * v12 + v22;
        let v27 = v25 + v23;
        let v29 = v19 * v13;
        let v30 = v28 * v13 + v26;
        let v31 = v29 + v27;
        let v32 = xe.trans_scale[3];
        let v33 = v32 * v30;
        let v34 = v32 * v31;
        let v36 = v17 * v14 + v18 * v15 + v19 * v16;
        let v37 = v14 * v20 + v15 * v35;
        let v39 = v16 * v38 + v37;
        let v40 = v14 * v21 + v15 * v24;
        let v41 = v16 * v28;
        let v42 = v6 - v3;
        let v43 = v41 + v40;
        let v44 = v34 + xe.trans_scale[0];
        let v45 = v33 + xe.trans_scale[2];
        let v46 = if (db.qword_0.trunc::<u16>().cast_signed()) < 0 {
            sea - ty_s
        } else {
            (v11 * v20 + v12 * v35 + v13 * v38) * v32 + xe.trans_scale[1]
        };
        let mut v47 = v42 + x1;
        let v48 = v36 * v32;
        let v49 = v39 * v32;
        let v50 = v43 * v32;
        let [v51, v52, v53] = [p.base.position_c.x, p.base.position_c.y, p.base.position_c.z];
        let v54 = db.float_258;
        let v56 = v52 - v46;
        let v57 = v53 - v45;
        let v58 = v51 - v44;
        let v59 = v56 * v56;
        let v60 = v57 * v57;
        if !(v54 == 0.0) && (v60 + (v59 + v58 * v58)).sqrt() > v54 * v47 {
            let v130 = v3 - v5;
            v47 += v130;
            set_age(p, v3 - v130);
        }
        let h = &HERMITE;
        let v61 = x1 / v47;
        let v62 = v61 * v61;
        let v63 = v61 * v62;
        let (v64, v66, v68) = (h[0][0], h[0][1], h[0][2]);
        let v65 = v64 * v63;
        let v67 = v66 * v62 + v65;
        let v69 = v61 * v68 + v67;
        let (v70, v72, v74) = (h[1][0], h[1][1], h[1][2]);
        let v71 = v63 * v70;
        let v73 = v62 * v72 + v71;
        let v75 = v61 * v74 + v73;
        let (v76, v78, v80) = (h[2][0], h[2][1], h[2][2]);
        let v77 = v63 * v76;
        let v79 = v62 * v78 + v77;
        let v81 = v61 * v80 + v79;
        let v82 = 3.0f32 * v62;
        let (v83, v85, v87) = (h[3][0], h[3][1], h[3][2]);
        let v84 = v63 * v83;
        let v86 = v62 * v85 + v84;
        let v88 = v61 * v87 + v86;
        let v89 = v61 + v61;
        let v90 = v64 * v82 + v66 * v89 + v68;
        let v91 = v69 + h[0][3];
        let v92 = h[0][3] * 0.0 + v90;
        let v93 = v70 * v82 + v72 * v89 + v74;
        let v94 = v75 + h[1][3];
        let v95 = h[1][3] * 0.0 + v93;
        let v96 = v76 * v82 + v78 * v89 + v80;
        let v97 = h[2][3];
        let v98 = v81 + v97;
        let v99 = v97 * 0.0 + v96;
        let v100 = v82 * v83 + v89 * v85 + v87;
        let v101 = h[3][3];
        let v102 = v88 + v101;
        let v103 = v101 * 0.0 + v100;
        let v104 = v98 * v47;
        let v105 = v102 * v47;
        let v106 = v92 / v47;
        let v107 = v95 / v47;
        let v108 = v51 * v91 + v44 * v94;
        let v109 = v52 * v91 + v46 * v94;
        let v110 = v91 * v53 + v94 * v45;
        let [v111, vy, vz] = pvel(p);
        let v112 = v104 * v111 + v108;
        let v113 = v104 * vy + v109;
        let v114 = v104 * vz + v110;
        let v115 = v48 * v105 + v112;
        let v116 = v49 * v105 + v113;
        let v117 = v105 * v50 + v114;
        let v118 = v51 * v106;
        let v119 = v52 * v106;
        let v120 = v106 * v53;
        let v121 = v44 * v107 + v118;
        let v122 = v46 * v107 + v119;
        let v123 = v107 * v45 + v120;
        let v124 = v111 * v99 + v121;
        let v125 = vy * v99 + v122;
        let v126 = v99 * vz + v123;
        let v127 = v48 * v103 + v124;
        let v128 = v49 * v103 + v125;
        let v129 = v103 * v50 + v126;
        p.base.position_c = Vector3::new(v115, v116, v117);
        set_pvel(p, [v127, v128, v129]);
    }

    /// Places the particle at world position (x, alt, z), converted into the effect's local space: subtract the source translation, divide by its scale, and apply the transposed rotation. The same sums are used in the other terrain placement path.
    fn place_on_terrain(&self, p: &mut EffectsParticle, x: f32, alt: f32, z: f32) -> [Vector3; 3] {
        let (r, t) = {
            let s = self.st.borrow();
            (s.xf_source.rot.rows, s.xf_source.trans_scale)
        };
        let v24 = x - t[0];
        let v25 = alt - t[1];
        let v26 = z - t[2];
        let v27 = K_ONE / t[3];
        let v28 = v24 * v27;
        let v29 = v25 * v27;
        let v30 = v27 * v26;
        let v31 = r[0].x * v28 + r[1].x * v29 + r[2].x * v30;
        let v32 = r[0].y * v28 + r[1].y * v29;
        let v33 = r[2].y * v30 + v32;
        let v34 = v28 * r[0].z + v29 * r[1].z + v30 * r[2].z;
        p.base.position_c = Vector3::new(v31, v33, v34);
        r
    }

    /// Applies terrain interaction. `pos` is the particle's world position.
    /// Below sea level, with a water chance (1 always, else a random draw), the `_water` effect spawns at the surface if it exists, and the particle dies (returns false). Then the effect maps are consulted (none: true).
    /// Without flag bit 10, the terrain applies. With a stick value of 0, a particle under the ground (any particle under it, for bit 9) is put back on it and its velocity loses the component into the ground normal. Otherwise, if under the nearest grid altitude, the `_terrain` effect spawns, and then by the stick chance (0 never, 1 always, else random) the particle dies or bounces off the normal scaled by the stick value.
    /// With bit 10 set, the effect maps' height one step ahead along the velocity decides. Below the kill threshold, the particle dies. Below the push threshold, it is pushed along the map normal (the particle's velocity, or with bit 23 a random-walk velocity keeping its length). The maps interface is released at the end.
    pub fn apply_terrain_forces(&self, p: &mut EffectsParticle, pos: &Vector3, dt: f32) -> bool {
        let d = self.desc();
        let db = &d.base;
        let sea = self.st.borrow().sea_level;
        if sea > pos.y {
            let v4 = db.float_1c4;
            if !(v4 == 0.0) {
                let water = if v4 == 1.0 {
                    true
                } else {
                    let r = PARTICLES_EFFECT_RANDOM
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .random_double_uniform();
                    f64::from(db.float_1c4) >= r
                };
                if water {
                    if self.st.borrow().has_water_effect == 0 {
                        return false;
                    }
                    self.trigger_effect(b"_water", &Vector3::new(pos.x, sea, pos.z));
                    return false;
                }
            }
        }
        let mgr = ctx().try_effects_manager();
        let maps = mgr.as_ref().and_then(|m| m.get_effect_maps());
        let Some(maps) = maps else {
            return true;
        };
        let f1 = (db.qword_0 >> 8).trunc::<u8>();
        let terrain = || self.terrain.borrow().clone().expect("ApplyTerrainForces: no terrain (+0x250)");
        let v14;
        if f1 & 4 == 0 {
            if db.floats_1a8[0] == 0.0 {
                let v17 = terrain().get_altitude(pos.x, pos.z);
                v14 = true;
                if f1 & 2 != 0 || v17 > pos.y {
                    self.place_on_terrain(p, pos.x, v17, pos.z);
                    let mut n = Vector3::new(K_ZERO, K_ZERO, K_ZERO);
                    terrain().get_lerped_normal(pos.x, pos.z, &mut n);
                    let [v38, vy, vz] = pvel(p);
                    let v41 = v38 * n.x;
                    let v46 = vz * n.z;
                    let v47 = v41 + vy * n.y;
                    let v49 = v46 + v47;
                    if v49 < -0.0 {
                        set_pvel(p, [v38 - n.x * v49, vy - n.y * v49, vz - n.z * v49]);
                    }
                }
            } else {
                let v19 = terrain().get_altitude_at_nearest_grid(pos.x, pos.z);
                let mut stick = false;
                if v19 > pos.y {
                    let v59 = terrain().get_altitude(pos.x, pos.z);
                    if self.st.borrow().has_terrain_effect != 0 {
                        self.trigger_effect(b"_terrain", &Vector3::new(pos.x, v59, pos.z));
                    }
                    let v62 = db.float_1c0;
                    let bounce = if v62 == 0.0 {
                        true
                    } else if v62 == 1.0 {
                        false
                    } else {
                        let r = PARTICLES_EFFECT_RANDOM
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .random_double_uniform();
                        !(f64::from(db.float_1c0) >= r)
                    };
                    if bounce {
                        let r = self.place_on_terrain(p, pos.x, v59, pos.z);
                        let mut n = Vector3::new(K_ZERO, K_ZERO, K_ZERO);
                        terrain().get_lerped_normal(pos.x, pos.z, &mut n);
                        let (v80, v81, nz) = (n.x, n.y, n.z);
                        let v87 = r[1].x * v81 + r[0].x * v80;
                        let v90 = nz * r[2].x + v87;
                        let v96 = r[1].y * v81 + r[0].y * v80;
                        let v99 = nz * r[2].y + v96;
                        let v105 = v81 * r[1].z + v80 * r[0].z;
                        let v108 = nz * r[2].z + v105;
                        let v111 = db.floats_1a8[0] + 1.0;
                        let [v112, v113, v119] = pvel(p);
                        let v118 = v99 * v113 + v90 * v112;
                        let v121 = v108 * v119 + v118;
                        let v123 = v121 * v111;
                        set_pvel(p, [v112 - v90 * v123, v113 - v99 * v123, v119 - v123 * v108]);
                    } else {
                        stick = true;
                    }
                }
                v14 = !stick;
            }
        } else {
            let v127 = db.floats_1a8[3];
            let v128 = p.base.position_c.x;
            let [v129, vy, vz] = pvel(p);
            let v132 = v127 * vy;
            let v135 = vz * v127;
            let v136 = v129 * v127;
            let v139 = v129 * v129;
            let v141 = vz * vz;
            let v144 = v139 + vy * vy;
            let v146 = (v141 + v144).sqrt();
            let v150 = K_ONE / (if v146 > 10.0 { v146 } else { 10.0 });
            let v152 = v132 * v150;
            let v154 = v150 * v135;
            let v155 = v150 * v136;
            let v158 = v152 + p.base.position_c.y;
            let v160 = p.base.position_c.z + v154;
            let v161 = v128 + v155;
            let (r, t, f258, f25c) = {
                let s = self.st.borrow();
                (s.xf_source.rot.rows, s.xf_source.trans_scale, s.terrain_size_x, s.terrain_size_z)
            };
            let v165 = r[0].y * v158;
            let v169 = r[0].z * v160;
            let v170 = r[0].x * v161;
            let v173 = v169 + (v165 + v170);
            let v175 = t[3];
            let v177 = v173 * v175 + t[0];
            v14 = true;
            if v177 > 0.0 {
                let v179 = r[2].y * v158;
                let v181 = r[2].z * v160;
                let v182 = r[2].x * v161;
                let v186 = v179 + v182;
                let v188 = v181 + v186;
                let v190 = v188 * v175 + t[2];
                if v190 > 0.0 && f258 > v177 && f25c > v190 {
                    let v191 = r[1].x * v161;
                    let v195 = v158 * r[1].y + v191;
                    let v199 = v160 * r[1].z + v195;
                    let v201 = v199 * v175 + t[1];
                    let v203 = maps.map_lerped_height(0, v177, v190);
                    let v204 = v201 - v203;
                    if db.float_1bc > v204 {
                        drop(maps);
                        return false;
                    }
                    if db.floats_1a8[1] > v204 {
                        let n = maps.map_lerped_normal(0, v177, v190);
                        let v209 = db.floats_1a8[1] - v204;
                        let v211 = v209 * v209;
                        let v214 = v211 * n.y;
                        let v217 = v211 * n.x;
                        let v218 = v211 * n.z;
                        let v221 = v214 * db.floats_1a8[4];
                        let v226 = dt * db.floats_1a8[2];
                        if (db.qword_0 >> 16).trunc::<u8>() & 0x80 == 0 {
                            let [ax, ay, az] = pvel(p);
                            set_pvel(p, [v217 * v226 + ax, v221 * v226 + ay, v226 * v218 + az]);
                        } else {
                            let mut s = self.st.borrow_mut();
                            let [v234, v235, v236] = s.random_walk_velocity;
                            let v243 = v221 * v226;
                            let v245 = v217 * v226;
                            let v246 = v218 * v226;
                            let v249 = v234 + v245;
                            let v250 = v236 + v246;
                            let v251 = v243 + v235;
                            s.random_walk_velocity = [v249, v251, v250];
                            let v253 = v251 * v251;
                            let v256 = v250 * v250;
                            let v257 = v249 * v249 + v253;
                            let v259 = v257 + v256;
                            if v259 > 0.0 {
                                let v261 = v234 * v234;
                                let v262 = v235 * v235;
                                let v264 = v262 + v261;
                                let v266 = v236 * v236 + v264;
                                let v268 = v266.sqrt();
                                let v269 = v259.sqrt();
                                let v271 = v268 / v269;
                                s.random_walk_velocity = [v249 * v271, v251 * v271, v271 * v250];
                            }
                        }
                    }
                }
            }
        }
        drop(maps);
        v14
    }

    /// Checks for building collisions. Queries the occupants in the 2 m box around the particle (all types, no filter). The first building or prop of the two collision types kills the particle. The occupant list is released afterwards.
    /// Unlike the original game, the filter object and the temporary city-cell bit grid are not created, since they have no effect. The bounding city-cell query is still made.
    pub fn test_building_collision(&self, p: &mut EffectsParticle) {
        let (x, y, z) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
        let min = [x + -1.0, y + -1.0, z + -1.0];
        let max = [x + 1.0, 1.0 + y, z + 1.0];
        let om = ctx().try_occupant_manager().expect("TestBuildingCollision: SL::spOccupantManager is null");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_b_box_filter(&mut list, Some(&min), Some(&max), None, 0xffff_ffff);
        for occ in &list {
            let t = occ.get_type();
            if BUILDING_COLLISION_TYPES.contains(&t) {
                let mut r = GridRect::<i32>::default();
                occ.get_bounding_city_cells(&mut r);
                p.base.alive = 0;
                break;
            }
        }
        om.release_occupant_list(&mut list);
        list.clear();
    }

    /// Recomputes the emitter box from every particle's position through the source transform, grown by the size curve's first value when not empty. With no particles it stays empty.
    pub fn update_active_particles_impl(&self) {
        self.st.borrow_mut().emitter_box = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let particles = self.sim.particles.borrow();
        if particles.is_empty() {
            return;
        }
        let (r, t) = {
            let s = self.st.borrow();
            (s.xf_source.rot.rows, s.xf_source.trans_scale)
        };
        let (m00, m01, m02) = (r[0].x, r[0].y, r[0].z);
        let (m10, m11, m12) = (r[1].x, r[1].y, r[1].z);
        let (m20, m21, m22) = (r[2].x, r[2].y, r[2].z);
        let (scale, off_x, off_y, off_z) = (t[3], t[0], t[1], t[2]);
        let (mut min_x, mut max_x, mut max_y, mut min_y, mut max_z, mut min_z) =
            (1.0f32, 0.0f32, 0.0f32, 1.0f32, 0.0f32, 1.0f32);
        let mut wz = 0.0f32;
        let mut s = self.st.borrow_mut();
        for p in particles.iter() {
            let (px, py, pz) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
            let rx = px * m00 + py * m01 + pz * m02;
            let ry = px * m10 + py * m11 + pz * m12;
            let rz = px * m20 + py * m21 + pz * m22;
            let wx = rx * scale + off_x;
            let wy = ry * scale + off_y;
            wz = rz * scale + off_z;
            let b = &mut s.emitter_box;
            if min_x > max_x {
                b[3] = wx;
                b[4] = wy;
                b[5] = wz;
                b[0] = wx;
                b[1] = wy;
                min_x = wx;
                max_x = wx;
                max_y = wy;
                min_y = wy;
                max_z = wz;
            } else {
                max_x = if max_x > wx { max_x } else { wx };
                b[3] = max_x;
                min_x = if min_x < wx { min_x } else { wx };
                b[0] = min_x;
                let next_max_y = if max_y > wy { max_y } else { wy };
                b[4] = next_max_y;
                let next_min_y = if min_y < wy { min_y } else { wy };
                b[1] = next_min_y;
                let next_max_z = if max_z > wz { max_z } else { wz };
                b[5] = next_max_z;
                wz = if min_z < wz { min_z } else { wz };
                max_y = next_max_y;
                min_y = next_min_y;
                max_z = next_max_z;
            }
            b[2] = wz;
            min_z = wz;
        }
        if !(min_x > max_x) {
            let grow = self.desc().base.floats_e0[0];
            s.emitter_box = [min_x - grow, min_y - grow, wz - grow, max_x + grow, max_y + grow, max_z + grow];
        }
    }

    /// Runs [`Self::render_active_particles_vb_with`] using the GL driver's fast-ATI check.
    pub fn render_active_particles_vb_impl(&self, dc: &dyn ParticlesDrawContext) {
        self.render_active_particles_vb_with(dc, is_fast_ati_card());
    }

    /// Does nothing without a texture. Otherwise sets the texture, resets the emitter box to empty, and renders particles in batches of a quarter of the vertex buffer's capacity.
    /// Per batch: gets the pool's indices and maps the vertex buffer (if mapping fails, returns). Writes each particle's quad, ARGB8 with 32-byte vertices, or ARGB32 with 56-byte vertices on a fast ATI card. Texture corners depend on flag bits 29/30. Then unmaps and draws.
    /// A non-empty box then grows by the size curve's first value. Unlike the original game, the vertex bytes left untouched by the reference (the second texture coordinates) are zero here.
    pub fn render_active_particles_vb_with(&self, dc: &dyn ParticlesDrawContext, fast_ati: bool) {
        let tex = self.st.borrow().texture_id;
        if tex == 0 {
            return;
        }
        dc.set_texture(tex, 0);
        self.st.borrow_mut().emitter_box = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let d = self.desc();
        let flags = d.base.qword_0.trunc::<u32>();
        let (tex_u0, tex_u1) = if flags & 0x4000_0000 != 0 { (1.0f32, 0.0f32) } else { (0.0, 1.0) };
        let (tex_v0, tex_v1) = if flags & 0x2000_0000 == 0 { (1.0f32, 0.0f32) } else { (0.0, 1.0) };
        let z = K_ZERO;
        let mut l80 = Vector3::new(z, z, z);
        let mut l64 = Vector3::new(z, z, z);
        let mut l96 = Vector3::new(z, z, z);
        let mut remaining = self.sim.particle_count.get();
        let ext =
            self.vertex_buffer_extension.borrow().clone().expect("RenderActiveParticlesVB: no extension (+0x248)");
        // SEAM: no driver implements this crate-local trait for GDriverVertexBufferExtension
        // (0x09cd86f9); geometry_sourced_particles_effect.rs has a second one.
        let ext = framework::concrete_slot::role_of::<dyn ParticlesVertexBufferExtension, _>(&ext)
            .expect("RenderActiveParticlesVB: +0x248 is not a cIGZGDriverVertexBufferExtension");
        let batch = (ext.max_vertices(0) >> 2).cast_signed();
        let max_index = (d.base.vectors_b0.len().trunc::<i32>()).wrapping_sub(1);
        let mut next = 0usize;
        while remaining > 0 {
            let count = if batch <= remaining { batch } else { remaining };
            let mut pool = self.primitive_pool.borrow_mut();
            pool.restart_arrays();
            pool.get_prim_indices(count.cast_unsigned());
            let vert_count = pool.vertices_per_prim.wrapping_mul(count.cast_unsigned());
            let byte_len = fvf_size_0x242(fast_ati).wrapping_mul(count.cast_unsigned()) << 2;
            if !ext.get_vertices(0, vert_count) {
                return;
            }
            let quad = if fast_ati { 0xe0 } else { 0x80 };
            let mut buf = vec![0u8; quad * count.wrap::<usize>()];
            let particles = self.sim.particles.borrow();
            for q in 0..count.wrap::<usize>() {
                let p = &particles[next];
                let v = &mut buf[q * quad..(q + 1) * quad];
                if fast_ati {
                    let l152 = self.process_particle_core(&d, p, max_index, &mut l80, &mut l64, &mut l96);
                    let col = |v: &mut [u8], o: usize| {
                        for (k, c) in l152.iter().enumerate() {
                            put_f32(v, o + 4 * k, *c);
                        }
                    };
                    put_f32(v, 0x00, l80.x + l64.x);
                    put_f32(v, 0x04, l80.y + l64.y);
                    put_f32(v, 0x08, l80.z + l64.z);
                    col(v, 0x18);
                    put_f32(v, 0x28, tex_v1);
                    put_f32(v, 0x2c, tex_u0);
                    put_f32(v, 0x38, l80.x);
                    put_f32(v, 0x3c, l80.y);
                    put_f32(v, 0x40, l80.z);
                    col(v, 0x50);
                    put_f32(v, 0x60, 0.0);
                    put_f32(v, 0x64, tex_u1);
                    let (cx, cy, cz) = (l80.x + l96.x, l80.y + l96.y, l80.z + l96.z);
                    put_f32(v, 0x70, cx);
                    put_f32(v, 0x74, cy);
                    put_f32(v, 0x78, cz);
                    col(v, 0x88);
                    put_f32(v, 0x98, tex_v0);
                    put_f32(v, 0x9c, tex_u1);
                    put_f32(v, 0xa8, cx + l64.x);
                    put_f32(v, 0xac, cy + l64.y);
                    put_f32(v, 0xb0, cz + l64.z);
                    col(v, 0xc0);
                    put_f32(v, 0xd0, 1.0);
                    put_f32(v, 0xd4, tex_u0);
                } else {
                    let l152 = argb8(self.process_particle_core(&d, p, max_index, &mut l80, &mut l64, &mut l96));
                    put_f32(v, 0x00, l80.x + l64.x);
                    put_f32(v, 0x04, l80.y + l64.y);
                    put_f32(v, 0x08, l80.z + l64.z);
                    v[0x0c..0x10].copy_from_slice(&l152);
                    put_f32(v, 0x10, tex_v1);
                    put_f32(v, 0x14, tex_u0);
                    put_f32(v, 0x20, l80.x);
                    put_f32(v, 0x24, l80.y);
                    put_f32(v, 0x28, l80.z);
                    v[0x2c..0x30].copy_from_slice(&l152);
                    put_f32(v, 0x30, 0.0);
                    put_f32(v, 0x34, tex_u1);
                    let (px, py, pz) = (l80.x + l96.x, l80.y + l96.y, l80.z + l96.z);
                    put_f32(v, 0x40, px);
                    put_f32(v, 0x44, py);
                    put_f32(v, 0x48, pz);
                    v[0x4c..0x50].copy_from_slice(&l152);
                    put_f32(v, 0x50, tex_v0);
                    put_f32(v, 0x54, tex_u1);
                    put_f32(v, 0x60, px + l64.x);
                    put_f32(v, 0x64, py + l64.y);
                    put_f32(v, 0x68, pz + l64.z);
                    v[0x6c..0x70].copy_from_slice(&l152);
                    put_f32(v, 0x70, 1.0);
                    put_f32(v, 0x74, tex_u0);
                }
                next += 1;
            }
            drop(particles);
            ext.release_vertices(0, &buf);
            let used = pool.indices_used();
            let idx: &[u16] = pool.indices();
            ext.draw_indexed(0, 0, used, idx, &buf, byte_len);
            drop(pool);
            remaining -= count;
        }
        let mut s = self.st.borrow_mut();
        let (rx, ry) = (s.emitter_box[0], s.emitter_box[3]);
        if !(rx > ry) {
            let rz = d.base.floats_e0[0];
            s.emitter_box[0] = rx - rz;
            s.emitter_box[1] -= rz;
            s.emitter_box[2] -= rz;
            s.emitter_box[3] = ry + rz;
            s.emitter_box[4] += rz;
            s.emitter_box[5] += rz;
        }
    }

    /// For a height-based emitted particle, its x/z through the source transform must fall inside the terrain, else it dies (false).
    /// Terrain altitude there: flag bit 16 keeps the particle only if altitude minus sea level lies within [min, max]. Bits 17/18 query the city's seaport developer for the cell's sea access (bit 17: no low nibble kills; otherwise anything but 0x80 kills).
    /// With bit 14 clear, the particle stays where it is without bit 15, and goes to sea level with it. With bit 14 set and bit 15 set, the height is at least sea level. The particle goes to that height plus a random offset in the emission volume's y range, back in local space. Returns true.
    pub fn do_height_based_emit(&self, p: &mut EffectsParticle) -> bool {
        let (r, t, f258, f25c, sea, ymin, ymax) = {
            let s = self.st.borrow();
            (
                s.xf_source.rot.rows,
                s.xf_source.trans_scale,
                s.terrain_size_x,
                s.terrain_size_z,
                s.sea_level,
                s.emission_volume[1],
                s.emission_volume[4],
            )
        };
        let (x, y, z) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
        let local_x = r[0].z * z + (r[0].x * x + r[0].y * y);
        let scale = t[3];
        let src_x = local_x * scale + t[0];
        if src_x >= 0.0 {
            let x_term = x * r[2].x;
            let z_term = z * r[2].z;
            let y_term = y * r[2].y;
            let xy_sum = x_term + y_term;
            let xyz_sum = z_term + xy_sum;
            let src_z = scale * xyz_sum + t[2];
            if src_z >= 0.0 && f258 > src_x && f25c > src_z {
                let terrain = self.terrain.borrow().clone().expect("DoHeightBasedEmit: no terrain (+0x250)");
                let mut altitude = terrain.get_altitude(src_x, src_z);
                let d = self.desc();
                let flags = d.base.qword_0;
                if flags & 0x1_0000 != 0 {
                    let rel_alt = altitude - sea;
                    if d.base.float_1c8 > rel_alt || rel_alt > d.base.float_1cc {
                        p.base.alive = 0;
                        return false;
                    }
                }
                let mut flags_wide = u64::from(flags.trunc::<u32>());
                if FLAGS_LAKE_SEA & flags_wide != 0 {
                    let city = ctx().try_city().expect("DoHeightBasedEmit: SL::spCity is null");
                    let (mut cx, mut cz) = (0i32, 0i32);
                    city.position_to_cell(src_x, src_z, &mut cx, &mut cz);
                    let dev = city.get_seaport_developer().expect("DoHeightBasedEmit: no seaport developer");
                    let sea_access = dev.get_cell_sea_access(cx.cast_unsigned(), cz.cast_unsigned()).trunc::<u8>();
                    flags_wide = self.desc().base.qword_0;
                    let mut kill = sea_access != 0x80;
                    if flags_wide.trunc::<u32>() & 0x2_0000 != 0 {
                        kill = sea_access.trailing_zeros() >= 4;
                    }
                    if kill {
                        p.base.alive = 0;
                        return false;
                    }
                }
                let low_flags = (flags_wide.trunc::<u16>()).cast_signed();
                if (flags_wide >> 8).trunc::<u8>() & 0x40 == 0 {
                    if low_flags >= 0 {
                        return true;
                    }
                    altitude = sea;
                } else if low_flags < 0 && sea > altitude {
                    altitude = sea;
                }
                let r4 = PARTICLES_EFFECT_RANDOM
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .random_double_range_uniform(f64::from(ymin), f64::from(ymax));
                let new_y = (f64::from(altitude) + r4).to_f32_lossy();
                let dx = src_x - t[0];
                let dy = new_y - t[1];
                let dz = src_z - t[2];
                let local_y = K_ONE / scale;
                let local_z = dx * local_y;
                let out_x = dy * local_y;
                let out_y = local_y * dz;
                let out_z = r[0].x * local_z + r[1].x * out_x + r[2].x * out_y;
                let new_x = r[0].y * local_z + r[1].y * out_x + r[2].y * out_y;
                let new_z = local_z * r[0].z + out_x * r[1].z + out_y * r[2].z;
                p.base.position_c = Vector3::new(out_z, new_x, new_z);
                return true;
            }
        }
        p.base.alive = 0;
        false
    }
}

// ===================================================================== R-O0-05d

/// Constant 1.0 used in particle initialisation: the `1 -/+ jitter` ranges, and the 0x20 flag's factor when the description's value is zero.
const INIT_ONE: f32 = 1.0;
/// Squared-distance threshold (0.0001): below it, the spread from the description's point is skipped.
const INIT_SPREAD_EPSILON: f32 = 0.0001;
/// Constant 0.5.
const INIT_HALF: f32 = 0.5;
/// 1/(2*pi), stored as the f32 bit pattern 0x3e22f983.
const INV_TWO_PI: f32 = f32::from_bits(0x3e22_f983);

impl ParticlesEffect {
    /// One draw from the particle RNG over a uniform range. The lock is held only for the call (height-based emission draws too).
    fn draw_range(lo: f64, hi: f64) -> f64 {
        PARTICLES_EFFECT_RANDOM
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .random_double_range_uniform(lo, hi)
    }

    /// Initialises a new particle, drawing random values in this order: life (from the description's range), with age zeroed; x, y, z within the emission volume; velocity per axis; then speed times the speed factor, with a non-zero velocity scaled to it.
    /// If the description's spread-from-point factor is positive, the velocity gains the direction from the spread point to the particle times that factor (skipped when closer than the spread epsilon). Position and velocity go through the effect transform's rotation. The position also goes through its scale and translation, and the velocity gets the transform's extra factor.
    /// For special-emit flags, height-based emission runs, and a particle it kills is left there. Flag 0x20 moves the position by half the velocity times the first size value over speed, scaled by the camera-axis velocity length over its factor when that factor is non-zero.
    /// Then the low byte of the flags is cleared, and six jittered draws fill the size, the following values and the spin, scaled by the description's factors. Without bit 0 of the description's flags, the global factor scales the size. Flag bit 22 applies the transform's scale instead. When the transform flag is 1, the rotation angle (atan2 of the rotation matrix entries, divided by 2pi) is added to the spin.
    /// Returns nothing. Whether the particle lives is given by its alive flag.
    pub fn init_effects_particle(&self, p: &mut EffectsParticle) {
        p.base.alive = 1;
        let d = self.desc();
        let life = Self::draw_range(f64::from(d.base.float_18), f64::from(d.base.float_1c)).to_f32_lossy();
        p.base.words_4[1] = life.to_bits();
        p.base.words_4[0] = 0;
        let vol = self.st.borrow().emission_volume;
        let x = Self::draw_range(f64::from(vol[0]), f64::from(vol[3])).to_f32_lossy();
        let y = Self::draw_range(f64::from(vol[1]), f64::from(vol[4])).to_f32_lossy();
        let z = Self::draw_range(f64::from(vol[2]), f64::from(vol[5])).to_f32_lossy();
        p.base.position_c = Vector3::new(x, y, z);
        let d = self.desc();
        let db = &d.base;
        let r4 = Self::draw_range(f64::from(db.float_3c), f64::from(db.float_48)).to_f32_lossy();
        let r5 = Self::draw_range(f64::from(db.float_40), f64::from(db.float_4c)).to_f32_lossy();
        let r6 = Self::draw_range(f64::from(db.float_44), f64::from(db.float_50)).to_f32_lossy();
        set_pvel(p, [r4, r5, r6]);
        let speed_factor = self.st.borrow().float_params_21c[2];
        let d = self.desc();
        let speed =
            Self::draw_range(f64::from(d.base.float_54), f64::from(d.base.float_58)).to_f32_lossy() * speed_factor;
        let [mut vx, mut vy, mut vz] = pvel(p);
        let speed_sq = vz * vz + (vx * vx + vy * vy);
        if speed_sq > 0.0 {
            let speed_norm = speed / speed_sq.sqrt();
            vx *= speed_norm;
            vy *= speed_norm;
            vz *= speed_norm;
            set_pvel(p, [vx, vy, vz]);
        }
        let d = self.desc();
        let spread = d.base.float_148;
        let (px, py, pz) = (p.base.position_c.x, p.base.position_c.y, p.base.position_c.z);
        if spread > 0.0 {
            let dx_spread = px - d.base.float_14c;
            let dy_spread = py - d.base.float_150;
            let dz_spread = pz - d.base.float_154;
            let dist_sq = dz_spread * dz_spread + (dx_spread * dx_spread + dy_spread * dy_spread);
            if !(INIT_SPREAD_EPSILON > dist_sq) {
                let spread_scale = spread / dist_sq.sqrt();
                vx += dx_spread * spread_scale;
                vy += dy_spread * spread_scale;
                vz += dz_spread * spread_scale;
                set_pvel(p, [vx, vy, vz]);
            }
        }
        {
            let s = self.st.borrow();
            let r = &s.xf_effect.rot.rows;
            let t = s.xf_effect.trans_scale;
            let wx = r[0].x * px + r[0].y * py + r[0].z * pz;
            let wy = r[1].x * px + r[1].y * py + r[1].z * pz;
            let wz = px * r[2].x + py * r[2].y + pz * r[2].z;
            let scale = t[3];
            p.base.position_c = Vector3::new(wx * scale + t[0], wy * scale + t[1], wz * scale + t[2]);
            let vel_wx = r[0].x * vx + r[0].y * vy + r[0].z * vz;
            let vel_wy = r[1].x * vx + r[1].y * vy + r[1].z * vz;
            let vel_wz = vx * r[2].x + vy * r[2].y + vz * r[2].z;
            set_pvel(p, [vel_wx + s.velocity_offset[0], vel_wy + s.velocity_offset[1], vel_wz + s.velocity_offset[2]]);
        }
        let mut flags = self.desc().base.qword_0;
        if u64::from(flags.trunc::<u32>()) & SPECIAL_EMIT != 0 {
            if !self.do_height_based_emit(p) {
                return;
            }
            flags = self.desc().base.qword_0;
        }
        if flags.trunc::<u8>() & 0x20 != 0 {
            let d = self.desc();
            let cam_x = d.base.float_134;
            let [cam_y, cam_len, cam_factor] = pvel(p);
            let cam_z = if cam_x == 0.0 {
                INIT_ONE
            } else {
                let c = self.st.borrow().camera_axes;
                let half_vel = c[4] * cam_len + c[3] * cam_y + c[5] * cam_factor;
                let lift = c[1] * cam_len + c[0] * cam_y + c[2] * cam_factor;
                (lift * lift + half_vel * half_vel).sqrt() / cam_x
            };
            let size = d.base.floats_e0[0];
            let value2 = K_ONE / speed;
            let value3 = cam_y * INIT_HALF * cam_z * size * value2;
            let spin = cam_len * INIT_HALF * cam_z * size * value2;
            let jit_a = value2 * (cam_factor * INIT_HALF * cam_z * size);
            p.base.position_c.x += value3;
            p.base.position_c.y += spin;
            p.base.position_c.z += jit_a;
        }
        p.base.word_18 &= !0xff;
        let jitter = |m: f32| Self::draw_range(f64::from(INIT_ONE - m), f64::from(m + INIT_ONE)).to_f32_lossy();
        let jit_b = jitter(self.desc().base.float_74);
        let (f23c, f220) = {
            let s = self.st.borrow();
            (s.param_type1_value, s.float_params_21c[1])
        };
        p.tail_words[3] = (jit_b * f23c * f220).to_bits();
        p.tail_words[4] = jitter(self.desc().base.float_78).to_bits();
        p.tail_words[6] = jitter(self.desc().base.float_84).to_bits();
        p.tail_words[7] = jitter(self.desc().base.float_88).to_bits();
        p.tail_words[8] = jitter(self.desc().base.float_8c).to_bits();
        p.tail_words[9] = jitter(self.desc().base.float_90).to_bits();
        let angle = self.desc().base.float_7c;
        let rot_angle =
            if angle > 0.0 { Self::draw_range(f64::from(-angle), f64::from(angle)).to_f32_lossy() } else { INIT_ONE };
        p.tail_words[5] = rot_angle.to_bits();
        let d = self.desc();
        if d.base.qword_10 & 1 == 0 {
            let spin_add = self.global().size_scale * f32::from_bits(p.tail_words[3]);
            p.tail_words[3] = spin_add.to_bits();
        }
        if (d.base.qword_0 >> 16).trunc::<u8>() & 0x40 != 0 {
            let jit_c = self.st.borrow().xf_effect.trans_scale[3] * f32::from_bits(p.tail_words[3]);
            p.tail_words[3] = jit_c.to_bits();
        }
        if d.base.byte_12d != 1 {
            return;
        }
        let (m00, m20) = {
            let s = self.st.borrow();
            (s.xf_effect.rot.rows[0].x, s.xf_effect.rot.rows[2].x)
        };
        let jit_d = atan2f(-m20, m00) * INV_TWO_PI;
        p.tail_words[5] = (rot_angle + jit_d).to_bits();
    }

    /// Creates a new particle record with the required fields zeroed, then initialises it. Never null. A particle killed by height-based emission comes back with its alive flag clear.
    /// Unlike the original game, the trailing fields start at zero rather than uninitialised memory. Initialisation overwrites them unless height-based emission kills the particle.
    pub fn create_particle_impl(&self) -> Box<EffectsParticle> {
        let mut p = Box::new(EffectsParticle { base: BaseParticle::new(), ..Default::default() });
        let z = K_ZERO.to_bits();
        for k in [0, 1, 2, 7, 8, 9] {
            p.tail_words[k] = z;
        }
        self.init_effects_particle(&mut p);
        p
    }

    /// Frees the particle if present.
    pub fn destroy_particle_impl(&self, p: Option<Box<EffectsParticle>>) {
        drop(p);
    }

    /// Reports whether the simulator base has started, by its started flag.
    pub fn is_started_impl(&self) -> bool {
        self.sim.started.get()
    }

    /// Releases the simulator base's reference. The last release runs the most-derived shutdown (final release).
    pub fn release_impl(&self, this: &(impl ParticlesEffectVirtuals + ?Sized)) -> u32 {
        crate::particle_system::simulator_release(&SimFace(this))
    }
}

impl Default for ParticlesEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl ParticlesEffectVirtuals for ParticlesEffect {
    fn effect(&self) -> &ParticlesEffect {
        self
    }
}

/// Releases the terrain, the vertex buffer extension and the texture binding, the primitive pool, the description and the simulator base. The `Rc` fields drop on their own, but the description's intrusive reference count is released here. The owning `Rc`/`Box` performs the final deallocation.
impl Drop for ParticlesEffect {
    fn drop(&mut self) {
        if let Some(d) = self.description.get_mut().take() {
            d.release();
        }
    }
}

/// The simulator base face of an effect: its slots that are virtual in
/// `ParticlesEffect` (Init, Shutdown, `CreateParticle`, `DestroyParticle`) reach the most derived
/// object `0`, which the caller passes (no stored back-pointer); the rest are the base's.
pub struct SimFace<'a, H: ParticlesEffectVirtuals + ?Sized>(pub &'a H);

impl<H: ParticlesEffectVirtuals + ?Sized> ParticleSimulator for SimFace<'_, H> {
    type Particle = EffectsParticle;
    fn base(&self) -> &ParticleSimulatorBase<EffectsParticle> {
        &self.0.effect().sim
    }
    /// Adds a reference, reached via the base-class adjustment.
    fn add_ref(&self) -> u32 {
        self.0.effect().add_ref_impl()
    }
    /// Releases a reference, reached via the base-class adjustment.
    fn release(&self) -> u32 {
        self.0.effect().release_impl(self.0)
    }
    /// slot 5: the thunk to the virtual Init (slot 9).
    fn init(&self) -> bool {
        self.0.init()
    }
    /// slot 6: the thunk to the virtual Shutdown (slot 10).
    fn shutdown(&self) {
        self.0.shutdown();
    }
    /// Forwards to `create_particle` through the base-class entry. Derived classes have their own forwarding entry for the same call.
    fn create_particle(&self) -> Box<EffectsParticle> {
        self.0.create_particle().expect("CreateParticle returned null (slot 16 of +0x8)")
    }
    /// slot 17: the thunk to the virtual `DestroyParticle` (slot 20).
    fn destroy_particle(&self, particle: Option<Box<EffectsParticle>>) {
        self.0.destroy_particle(particle);
    }
}

impl Object for ParticlesEffect {
    // The base query-interface is not overridden: no interface is exposed, and the effect is a member of its most derived object.
    // AddRef, Release and RefCount are kept as written: they do more than count (a forward to a base, a last-release action, a fake that logs the call).
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // AddRef, reached through the counting thunk.
            framework::refcount::Op::AddRef => self.add_ref_impl(),
            // Release, reached through the counting thunk.
            framework::refcount::Op::Release => self.release_impl(self),
            // The simulator base does not override the reference count, so the default count is used.
            framework::refcount::Op::Get => simulator_ref_count(&SimFace(self)),
        }
    }
}

impl ComponentEffect for ParticlesEffect {
    /// Vtable slot 0: start.
    fn start(&self, transition: VisualEffectTransitionType) {
        self.start_impl(self, transition);
    }
    /// Vtable slot 1: stop. The trait drops the bool the base returns.
    fn stop(&self, transition: VisualEffectTransitionType) {
        self.stop_impl(self, transition);
    }
    /// Vtable slot 2: is started.
    fn is_started(&self) -> bool {
        self.is_started_impl()
    }
    /// Vtable slot 3: set transforms.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        self.set_transforms_impl(source, effect);
    }
    /// Vtable slot 4: apply effect, which does nothing.
    fn apply_effect(&self, seconds: f32) {
        self.apply_effect_impl(seconds);
    }
    /// Vtable slot 5: set float params.
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        self.set_float_params_impl(self, param_type, values)
    }
    /// Vtable slot 6: set void params.
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        self.set_void_params_impl(self, param_type, values)
    }
    /// Vtable slot 7: add ref.
    fn add_ref(&self) -> u32 {
        self.add_ref_impl()
    }
    /// Vtable slot 8: release.
    fn release(&self) -> u32 {
        self.release_impl(self)
    }
}

// ===================================================================== DummyAutoOccupant

/// A stand-in occupant with its own position and one occupant group, handed to the automata controllers as the attractor.
pub struct DummyAutoOccupant {
    pub occ: Occupant,
    pub pos: Cell<[f32; 3]>,
    pub group: Cell<u32>,
    /// Self handle: the occupant messages carry `this` (`self_occupant`).
    me: std::rc::Weak<DummyAutoOccupant>,
}

impl DummyAutoOccupant {
    /// Built inline at the attractor site; the caller sets the position and group.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| DummyAutoOccupant {
            occ: Occupant::new(),
            pos: Cell::new([0.0; 3]),
            group: Cell::new(0),
            me: me.clone(),
        })
    }
    /// Returns the stored position.
    pub fn get_position_impl(&self, p: &mut [f32; 3]) {
        *p = self.pos.get();
    }
    /// Sets the stored position.
    pub fn set_position_impl(&self, p: &[f32; 3]) {
        self.pos.set(*p);
    }
    /// The bounding box is degenerate: the position is both corners.
    pub fn get_bounding_box_impl(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        *a = self.pos.get();
        *b = self.pos.get();
    }
    /// Returns true when `g` equals the stored occupant group.
    pub fn is_occupant_group_impl(&self, g: u32) -> bool {
        self.group.get() == g
    }
}

/// Drop adds nothing of its own; the base occupant part is dropped.
impl Drop for DummyAutoOccupant {
    fn drop(&mut self) {}
}

impl Object for DummyAutoOccupant {
    // No interfaces are defined here; the base occupant's and the property holder's interfaces are used, in that order.
    framework::interfaces! { DummyAutoOccupant {
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn ExemplarPropertyHolderInterface>,
        dyn PropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn PropertyHolderInterface>,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The count stays Occupant's, whose last Release runs FinalRelease (as the pilot occupants keep it).
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for DummyAutoOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.occ.write(self, s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.occ.read(s)
    }
    framework::gzclsid! {
        return CLSID_OCCUPANT
    }
}

impl OccupantInterface for DummyAutoOccupant {
    // Occupant messages carry this occupant, so `self_occupant` returns a handle to it. Returning None here made the effects manager's OccupantInserted handler panic.
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn init(&self) -> bool {
        self.occ.init(self)
    }
    fn shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    framework::delegate! { to self.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.get_position_impl(out_position);
    }
    fn set_position(&self, vector: &[f32; 3]) {
        self.set_position_impl(vector);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.get_bounding_box_impl(out_min, out_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut ::av_iface::GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, flags: i32);
        fn can_remove(&self, remove_flag: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlighted: bool) {
        self.occ.set_highlight(self, highlight, highlighted);
    }
    fn set_visibility(&self, visible: bool, enabled: bool) {
        self.occ.set_visibility(self, visible, enabled);
    }
    framework::delegate! { to self.occ;
        fn get_placeable_object(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>>);
    }
    fn is_occupant_group(&self, occupant_group: u32) -> bool {
        self.is_occupant_group_impl(occupant_group)
    }
    fn add_occupant_group(&self, group: u32) {
        self.occ.add_occupant_group(self, group);
    }
    fn get_occupant_groups(&self, out_values: &mut ::std::collections::BTreeSet<u32>) -> bool {
        self.occ.get_occupant_groups(self, out_values)
    }
    framework::delegate! { to self.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, box_values: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag: u32) {
        self.occ.set_flag(self, flag);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag: u32) {
        self.occ.clear_flag(self, flag);
    }
    fn is_flag_set(&self, flag_set: u32) -> bool {
        self.occ.is_flag_set(flag_set)
    }
    fn get_flags(&self) -> u32 {
        self.occ.get_flags()
    }
    fn creation_serial(&self) -> u64 {
        self.occ.creation_serial()
    }
}

/// Regression: occupant messages set their unknown to this occupant, so `self_occupant` must answer a handle. The dummy occupant built for the attractor update answered None before this was fixed.
#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn effect_state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<ParticlesEffectState>();
    }
}

#[cfg(test)]
#[test]
fn the_dummy_auto_occupant_posts_its_messages_with_itself() {
    let occ = DummyAutoOccupant::new();
    let me = occ.self_occupant().expect("the dummy occupant's self handle");
    assert!(Rc::ptr_eq(&me, &(occ.clone() as Rc<dyn OccupantInterface>)));
}

/// Token scenarios are checked on raw buffers with C-style fakes. Here the fakes are generated from the av_iface traits, and everything else is `unimplemented!`. Values are compared bit-for-bit.
#[cfg(test)]
mod tests_draw_context_mesh;

#[cfg(test)]
mod tests_render_pool_trailing_quads;

#[cfg(test)]
mod tests_render_particle_reads;

#[cfg(test)]
mod tests_set_description_scales {
    use super::*;

    /// More particles than wanted tops up nothing instead of wrapping to ~4 billion iterations.
    #[test]
    fn top_up_counter_is_none_when_count_exceeds_target() {
        assert_eq!(ParticlesEffect::missing_particle_counter(10, 3), None);
        assert_eq!(ParticlesEffect::missing_particle_counter(3, 3), None);
        let k = ParticlesEffect::missing_particle_counter(3, 5).unwrap();
        assert_eq!(0u32.wrapping_sub(k), 2);
    }

    /// Sets the four scale fields so they all start at 1.0; two of them are written with the 0x3f800000 bit pattern.
    /// The rate-curve code multiplies the emission rate by the field for float param 2, so an effect that never sets float param 2, such as the puffy clouds of `cloudfx_cheap_slave`, still emits.
    #[test]
    fn set_description_starts_the_four_scales_at_one() {
        let e = ParticlesEffect::new();
        {
            let mut s = e.st.borrow_mut();
            s.float_params_21c = [0.0; 4];
            s.param_type2_value = 0.0;
            s.param_type1_value = 0.0;
        }
        e.set_description_impl(&e, &Rc::new(FxParticlesDescription::new()));
        let s = e.st.borrow();
        assert_eq!((s.float_params_21c[2], s.float_params_21c[3]), (1.0, 1.0), "+0x224, +0x228");
        assert_eq!((s.param_type2_value, s.param_type1_value), (1.0, 1.0), "+0x238, +0x23c");
    }
}
