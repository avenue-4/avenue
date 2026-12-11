//! The two base classes are held as members, `maps_base` and `collection`.
//! Unlike the original game, `cos` is computed in double precision and rounded to float, so the
//! result does not depend on the host's libm, which can differ by one ulp at rare angles.
//! The concrete visual effect is reached through [`ManagedVisualEffect`]. Its reference count is
//! `Object::ref_count`, its description flags and source transform are read from it, and
//! `ApplyEffect` takes a float.

#![allow(clippy::too_many_arguments)]

use framework::object::RoleLookup as _;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_api::msg::{self, MessageId, MessageServer2Ext, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use av_iface::*;
use framework::cmdline::CmdLine;
use framework::message2::{MessageRef, MessageServer2Interface};
use framework::random::RandomSuper;

use ::av_res::res_command_parser::FileParser;
use framework::libcxx::{LibcxxHash, UnorderedMap};
use framework::message2::{MessageTarget2Interface, TargetRef};

use crate::decal_effect::DecalEffect;
use crate::dynamic_particle_effect::DynamicParticleEffect;
use crate::effect_maps::EffectMaps;
use crate::effects_collection::{CameraParams, EffectKey, EffectsCollection};
use crate::effects_parser::LightDescription;
use crate::geometry_sourced_particles_effect::GeometrySourcedParticlesEffect;
use crate::misc_effect_definitions::DescriptionRec;
use crate::model_based_particles_effect::{
    ModelBasedParticlesEffect, ModelBasedParticlesEffectObj, ParticlesEffectBase,
};
use crate::particles_description::FxParticlesDescription;
use crate::particles_effect::{GlobalEffectParams, ParticlesEffect, ParticlesEffectVirtuals};
use crate::visual_effect::{ComponentRec, VisualEffect};
use ::av_scene3d::model::DrawContextModel;

/// The header constants (percentages, 3D colours, resource strings) are ported once as the `K_*` constants of [`crate::effects_parser`]. Here they are `&'static str` values, so there is nothing to do at startup.
pub fn static_init() {}

/// Queries for this IID are answered with the message-target base (`MessageTarget2Interface`).
pub const IID_EFFECTS_MANAGER_MESSAGE_TARGET: u32 = 0x452294aa;
/// Queries for this IID are answered with the effects collection sub-object (`EffectsCollectionInterface`).
pub const IID_EFFECTS_COLLECTION_SUB: u32 = 0xc97cf5ce;

/// Height map id the snow line overlay is added with.
pub const SNOWLINE_HEIGHT_MAP: u32 = 0x07f94207;

/// The concrete visual effect as the manager reads it (the `visual_effects` vector holds
/// shared pointers to it). Implemented by the class of sheet R-O0-03.
pub trait ManagedVisualEffect: VisualEffectInterface {
    /// The first word of the effect description, which holds the effect flags.
    fn description_flags(&self) -> u32;
    /// The effect's source transform, handed back to the effect when the camera rotation changes.
    fn source_transform(&self) -> Transform;
    /// Applies the visual effect for the given number of seconds.
    fn apply_effect(&self, seconds: f32);
}

/// The parts of the draw context that screen-flash drawing uses.
pub trait FlashDrawContext {
    /// The draw context's camera: three floats are read from it.
    fn camera_f3e4(&self) -> f32;
    fn camera_f3ec(&self) -> f32;
    fn camera_f158(&self) -> f32;
    /// Driver call for the viewport size: two ints out (the viewport width and height).
    fn driver_viewport_size(&mut self, w: &mut i32, h: &mut i32);
    /// `DrawContext::SetRenderState(PackedRenderStateBits` const&).
    fn set_render_state(&mut self, s: &PackedRenderStateBits);
    /// Driver fill rect call (rect {0, 0, w, h}, rgba, 0, 1).
    fn driver_fill_rect(&mut self, rect: &[i32; 4], rgba: &[f32; 4], flag_a: i32, flag_b: i32);
}

/// What a zero-time update of an off-screen particle effect depends on or writes, apart from
/// the particles themselves, which do not move when no time passes.
#[derive(PartialEq)]
struct SettledEffect {
    description: *const (),
    particles: i32,
    effect_transform: av_iface::types::Transform,
    source_transform: av_iface::types::Transform,
    bounds: [u32; 6],
    age: u64,
    emission: (u64, u32, u32),
}

/// The effect's state when a zero-time update off screen could be a repeat of the last one.
/// `None` when such an update still has something to do: a start still to be applied, emitters
/// that top up or burst without time passing, physics that reacts to the world, a random walk
/// that is due, or an empty effect waiting to stop.
fn settled_state(e: &ParticlesEffect) -> Option<SettledEffect> {
    const MAINTAIN_OR_BURST: u64 = 4 | 2;
    const RANDOM_WALK: u64 = 1 << 23;
    let description = e.description.borrow().clone()?;
    let flags = description.base.qword_0;
    let st = e.st.borrow();
    let particles = e.sim.particle_count.get();
    let busy = st.start_had_transition
        || flags & (MAINTAIN_OR_BURST | crate::particles_effect::EXTRA_PHYSICS_FLAGS) != 0
        || (flags & RANDOM_WALK != 0 && st.random_walk_timer <= 0.0)
        || (particles == 0 && (e.sim.in_delayed_stop.get() || e.sim.release_when_stopped.get()));
    (!busy).then(|| SettledEffect {
        description: Rc::as_ptr(&description).cast(),
        particles,
        effect_transform: st.xf_effect.clone(),
        source_transform: st.xf_source.clone(),
        bounds: st.emitter_box.map(f32::to_bits),
        age: st.time_since_start.to_bits(),
        emission: (st.emission_accumulator.to_bits(), st.next_burst_time, st.carried_fraction.to_bits()),
    })
}

/// Plain-data scalar state of [`EffectsManager`], kept in one `Send + Sync` record so a single
/// borrow reads or updates it as a unit.
#[derive(Clone, Copy, Debug)]
struct EffectsManagerState {
    /// Used by `DoMessage`, Shutdown, and `UpdateActiveVisualEffects`.
    update_enabled: u8,
    /// When set, occupant messages are ignored (DoOccupantInserted/Removed).
    ignore_occupants: u8,
    /// Used by `ActivateNewVisualEffects`; `KillOrphanedEffects` sets it.
    deferred_activation: u8,
    /// The animation clock, in microseconds.
    anim_time_us: u32,
    /// The same clock in seconds, as a float.
    anim_time_s: f32,
    reset_flag: u8,
    /// Starts at 5 in the constructor (`DoRenderPropertiesChanged`).
    lod_level: i32,
    lod_current: u32,
    /// Starts at -1.
    lod_previous: i32,
    running_effect_count: i32,
    drawn_particle_systems: i32,
    started_decal_count: i32,
    /// Starts at 0 and 1.0 (`movabsq $0x3f80000000000000`).
    density_bits: u32,
    density_blend: f32,
    /// Starts as the zero vector.
    wind: [f32; 3],
    /// The camera value `EndCollection` interpolates from `camera_params.f0` by the zoom.
    camera_zoom_height: f32,
    /// utilities value times the render float 11 (`DoZoomChanged`, `DoRenderPropertiesChanged`).
    particle_size_cap: f32,
    /// The flash duration (2.0; `StartScreenFlash` copies the description's value).
    flash_duration: f32,
    /// The flash progress (0..1).
    flash_t: f32,
    /// Rate per second; 0 ends the flash.
    flash_rate: f32,
    /// The flash fades with the distance to `flash_pos`.
    flash_positional: u8,
    /// A 2D vector.
    flash_pos: [f32; 2],
    flash_radius: f32,
    /// The tint duration (2.0f; `StartLightingTint` copies the description's duration).
    f1040: f32,
    /// The tint progress (0..1), and its rate (`f104c`) used by `update_lighting_tint_with`.
    f1048: f32,
    f104c: f32,
    /// Whether the debug maps are drawn (the "showMaps" cheat).
    show_maps: u8,
    /// The altitude of the tallest building.
    tallest_building: f32,
    /// The snow line overlay id (-1: none).
    snow_overlay: i32,
    /// The current height of the snowline (512.0).
    snow_line: f32,
    /// 300.0 and 600.0: the snow line heights that the snowline update blends.
    snow_high: f32,
    snow_low: f32,
    /// 200.0: the first float of the height map parameters.
    snow_fade: f32,
    /// Used by the message handler.
    f10d0: u8,
    /// Two floats (the message handler writes them, and the "prop" cheat places there).
    cursor_xz: [f32; 2],
    /// The thread id that Init ran on.
    f10f0: u32,
}

/// `EffectsManager`.
pub struct EffectsManager {
    /// Live play only: the off-screen particle effects seen during the current run of zero-time
    /// frames, by draw handle (see [`Self::repeats_last_culled_update`]).
    settled: RefCell<std::collections::HashMap<usize, SettledEffect>>,
    /// The effect-maps base object.
    pub maps_base: Rc<EffectMaps>,
    /// The effects collection base, `EffectsCollection`.
    pub collection: EffectsCollection,
    /// Set during Init and Shutdown.
    pub initialized: Cell<u8>,
    // The AddRef count is not kept: Release answers 1 and never lowers it, with no side effect.
    pub random: RefCell<RandomSuper>,
    /// The weather simulator, which Init takes a reference to (`DoEffectsTick` reads the ambient
    /// wind).
    pub weather_sim: RefCell<Option<Rc<dyn WeatherSimulatorInterface>>>,
    /// A list of shared references to visual effects.
    pub visual_effects: RefCell<Vec<Option<Rc<VisualEffect>>>>,
    /// The indices `NewVisualEffect` hands out (it pops the free list `fd30` into here).
    pub free_visual: RefCell<Vec<i32>>,
    /// The active effects, as indices into `visual_effects`.
    pub active_visual: RefCell<Vec<i32>>,
    /// The free slots of `visual_effects` (`NewVisualEffect` reuses its back; `DeactivateUnusedVisualEffects`).
    pub free_visual_slots: RefCell<Vec<i32>>,
    /// The decal, particles, dynamic particle, model based and geometry sourced
    /// effect pools: a list of shared references, a free list of ints and a list of ints each.
    pub decal_effects: RefCell<Vec<Option<Rc<DecalEffect>>>>,
    pub active_decals: RefCell<Vec<i32>>,
    pub free_decals: RefCell<Vec<i32>>,
    pub particles_effects: RefCell<Vec<Option<Rc<ParticlesEffect>>>>,
    pub active_particles: RefCell<Vec<i32>>,
    pub free_particles: RefCell<Vec<i32>>,
    pub dynamic_particle_effects: RefCell<Vec<Option<Rc<DynamicParticleEffect>>>>,
    pub active_dynamic: RefCell<Vec<i32>>,
    pub free_dynamic: RefCell<Vec<i32>>,
    pub model_based_effects: RefCell<Vec<Option<Rc<ModelBasedParticlesEffectObj>>>>,
    pub active_model_based: RefCell<Vec<i32>>,
    pub free_model_based: RefCell<Vec<i32>>,
    pub geometry_sourced_effects: RefCell<Vec<Option<Rc<GeometrySourcedParticlesEffect>>>>,
    pub active_geometry_sourced: RefCell<Vec<i32>>,
    pub free_geometry_sourced: RefCell<Vec<i32>>,
    /// The file parser that Init creates, used to parse files (`ParseFiles`) and read errors
    /// (`ErrorString`).
    pub file_parser: RefCell<Option<Rc<FileParser>>>,
    /// The effects parser that Init creates; it is released through its complete object, since the class has
    /// virtual bases.
    pub effects_parser: RefCell<Option<Rc<crate::effects_parser::EffectsParser>>>,
    /// The camera zoom level (-1 in the constructor; `DrawScreenFlashes` attenuates below 4).
    pub zoom: Cell<i32>,
    /// Statistics (`GetStatsString`).
    pub lod_offset: Cell<i32>,
    pub particle_count: Cell<i32>,
    /// Camera parameters, `CameraParams`.
    pub camera_params: RefCell<CameraParams>,
    /// The particle size cap, taken from the global effect parameters, times the view
    /// A callback timer, held as a member and built when Init's `start_tick` first needs it.
    pub tick_timer: RefCell<Option<::av_win::rz::CallbackTimer>>,
    /// A map from `EffectKey` to `i32`, which `EndCollection` fills from the
    /// bindings).
    pub effect_key_map: RefCell<UnorderedMap<EffectKey, i32, HashEffectKey>>,
    /// Message trigger type (`u32`) -> trigger index.
    pub trigger_map: RefCell<UnorderedMap<u32, i32>>,
    /// The screen flash colors, a list of `Vector3`.
    pub flash_colors: RefCell<Vec<Vector3>>,
    /// The screen flash alphas, a list of floats.
    pub flash_alphas: RefCell<Vec<f32>>,
    /// The flash materials.
    pub flash_add_state: RefCell<PackedRenderStateBits>,
    pub flash_sub_state: RefCell<PackedRenderStateBits>,
    /// A list of 3D vectors and a list of floats: the lighting tint.
    pub tint_colors: RefCell<Vec<Vector3>>,
    pub tint_alphas: RefCell<Vec<f32>>,
    /// The visual effect named "`atmospheric_effects`", and the one named "`water_effects`",
    /// created when render properties change. Shutdown stops each one, then releases it.
    pub f1050: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub f1058: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The effect maps, which Init creates.
    pub effect_maps: RefCell<Option<Rc<EffectMaps>>>,
    /// A list of pairs of a float and a particles effect (`f1088`: a list of particles effects).
    pub sorted_particles: RefCell<Vec<(f32, usize)>>,
    pub f1088: RefCell<Vec<usize>>,
    /// A list of reference-counted visual effects, used by the cheat handler.
    pub cheat_effects: RefCell<Vec<Option<Rc<dyn VisualEffectInterface>>>>,
    /// The renderer. Init takes a reference to it and adds a view object to it; Shutdown removes
    /// the view object from it.
    pub renderer: RefCell<Option<Rc<dyn Render3DInterface>>>,
    /// Used by Init and Shutdown.
    pub f10e8: RefCell<Option<Rc<dyn Object>>>,
    /// The effect key of each pooled visual effect, by address (see `set_visual_effect_key`:
    /// `visual_effect.rs` has no field for it yet).
    pub visual_keys: RefCell<framework::collections::HashMap<usize, EffectKey>>,
    /// Self handle: `&self` methods hand the manager to the renderer, the registry, the parser
    /// and new visual effects.
    me: Weak<EffectsManager>,
    /// Plain scalar state, see [`EffectsManagerState`].
    st: RefCell<EffectsManagerState>,
}

impl EffectsManager {
    /// Current `update_enabled`.
    pub(crate) fn update_enabled(&self) -> u8 {
        self.st.borrow().update_enabled
    }
    /// Sets `update_enabled`.
    pub(crate) fn set_update_enabled(&self, v: u8) {
        self.st.borrow_mut().update_enabled = v;
    }
    /// Current `ignore_occupants`.
    pub(crate) fn ignore_occupants(&self) -> u8 {
        self.st.borrow().ignore_occupants
    }
    /// Sets `ignore_occupants`.
    pub(crate) fn set_ignore_occupants(&self, v: u8) {
        self.st.borrow_mut().ignore_occupants = v;
    }
    /// Current `deferred_activation`.
    pub(crate) fn deferred_activation(&self) -> u8 {
        self.st.borrow().deferred_activation
    }
    /// Sets `deferred_activation`.
    pub(crate) fn set_deferred_activation(&self, v: u8) {
        self.st.borrow_mut().deferred_activation = v;
    }
    /// Current `anim_time_us`.
    pub(crate) fn anim_time_us(&self) -> u32 {
        self.st.borrow().anim_time_us
    }
    /// Sets `anim_time_us`.
    pub(crate) fn set_anim_time_us(&self, v: u32) {
        self.st.borrow_mut().anim_time_us = v;
    }
    /// Current `anim_time_s`.
    pub(crate) fn anim_time_s(&self) -> f32 {
        self.st.borrow().anim_time_s
    }
    /// Sets `anim_time_s`.
    pub(crate) fn set_anim_time_s(&self, v: f32) {
        self.st.borrow_mut().anim_time_s = v;
    }
    /// Current `reset_flag`.
    pub(crate) fn reset_flag(&self) -> u8 {
        self.st.borrow().reset_flag
    }
    /// Sets `reset_flag`.
    pub(crate) fn set_reset_flag(&self, v: u8) {
        self.st.borrow_mut().reset_flag = v;
    }
    /// Current `lod_level`.
    pub(crate) fn lod_level(&self) -> i32 {
        self.st.borrow().lod_level
    }
    /// Sets `lod_level`.
    pub(crate) fn set_lod_level(&self, v: i32) {
        self.st.borrow_mut().lod_level = v;
    }
    /// Current `lod_current`.
    pub(crate) fn lod_current(&self) -> u32 {
        self.st.borrow().lod_current
    }
    /// Sets `lod_current`.
    pub(crate) fn set_lod_current(&self, v: u32) {
        self.st.borrow_mut().lod_current = v;
    }
    /// Current `lod_previous`.
    pub(crate) fn lod_previous(&self) -> i32 {
        self.st.borrow().lod_previous
    }
    /// Sets `lod_previous`.
    pub(crate) fn set_lod_previous(&self, v: i32) {
        self.st.borrow_mut().lod_previous = v;
    }
    /// Current `running_effect_count`.
    pub(crate) fn running_effect_count(&self) -> i32 {
        self.st.borrow().running_effect_count
    }
    /// Sets `running_effect_count`.
    pub(crate) fn set_running_effect_count(&self, v: i32) {
        self.st.borrow_mut().running_effect_count = v;
    }
    /// Current `drawn_particle_systems`.
    pub(crate) fn drawn_particle_systems(&self) -> i32 {
        self.st.borrow().drawn_particle_systems
    }
    /// Sets `drawn_particle_systems`.
    pub(crate) fn set_drawn_particle_systems(&self, v: i32) {
        self.st.borrow_mut().drawn_particle_systems = v;
    }
    /// Current `started_decal_count`.
    pub(crate) fn started_decal_count(&self) -> i32 {
        self.st.borrow().started_decal_count
    }
    /// Sets `started_decal_count`.
    pub(crate) fn set_started_decal_count(&self, v: i32) {
        self.st.borrow_mut().started_decal_count = v;
    }
    /// Current `density_bits`.
    pub(crate) fn density_bits(&self) -> u32 {
        self.st.borrow().density_bits
    }
    /// Sets `density_bits`.
    pub(crate) fn set_density_bits(&self, v: u32) {
        self.st.borrow_mut().density_bits = v;
    }
    /// Current `density_blend`.
    pub(crate) fn density_blend(&self) -> f32 {
        self.st.borrow().density_blend
    }
    /// Sets `density_blend`.
    pub(crate) fn set_density_blend(&self, v: f32) {
        self.st.borrow_mut().density_blend = v;
    }
    /// Current `wind`.
    pub(crate) fn wind(&self) -> [f32; 3] {
        self.st.borrow().wind
    }
    /// Sets `wind`.
    pub(crate) fn set_wind(&self, v: [f32; 3]) {
        self.st.borrow_mut().wind = v;
    }
    /// Current `camera_zoom_height`.
    pub(crate) fn camera_zoom_height(&self) -> f32 {
        self.st.borrow().camera_zoom_height
    }
    /// Sets `camera_zoom_height`.
    pub(crate) fn set_camera_zoom_height(&self, v: f32) {
        self.st.borrow_mut().camera_zoom_height = v;
    }
    /// Current `particle_size_cap`.
    pub(crate) fn particle_size_cap(&self) -> f32 {
        self.st.borrow().particle_size_cap
    }
    /// Sets `particle_size_cap`.
    pub(crate) fn set_particle_size_cap(&self, v: f32) {
        self.st.borrow_mut().particle_size_cap = v;
    }
    /// Sets `flash_duration`.
    pub(crate) fn set_flash_duration(&self, v: f32) {
        self.st.borrow_mut().flash_duration = v;
    }
    /// Current `flash_t`.
    pub(crate) fn flash_t(&self) -> f32 {
        self.st.borrow().flash_t
    }
    /// Sets `flash_t`.
    pub(crate) fn set_flash_t(&self, v: f32) {
        self.st.borrow_mut().flash_t = v;
    }
    /// Current `flash_rate`.
    pub(crate) fn flash_rate(&self) -> f32 {
        self.st.borrow().flash_rate
    }
    /// Sets `flash_rate`.
    pub(crate) fn set_flash_rate(&self, v: f32) {
        self.st.borrow_mut().flash_rate = v;
    }
    /// Current `flash_positional`.
    pub(crate) fn flash_positional(&self) -> u8 {
        self.st.borrow().flash_positional
    }
    /// Sets `flash_positional`.
    pub(crate) fn set_flash_positional(&self, v: u8) {
        self.st.borrow_mut().flash_positional = v;
    }
    /// Current `flash_pos`.
    pub(crate) fn flash_pos(&self) -> [f32; 2] {
        self.st.borrow().flash_pos
    }
    /// Sets `flash_pos`.
    pub(crate) fn set_flash_pos(&self, v: [f32; 2]) {
        self.st.borrow_mut().flash_pos = v;
    }
    /// Current `flash_radius`.
    pub(crate) fn flash_radius(&self) -> f32 {
        self.st.borrow().flash_radius
    }
    /// Sets `flash_radius`.
    pub(crate) fn set_flash_radius(&self, v: f32) {
        self.st.borrow_mut().flash_radius = v;
    }
    /// Sets `f1040`.
    pub(crate) fn set_f1040(&self, v: f32) {
        self.st.borrow_mut().f1040 = v;
    }
    /// Current `f1048`.
    pub(crate) fn f1048(&self) -> f32 {
        self.st.borrow().f1048
    }
    /// Sets `f1048`.
    pub(crate) fn set_f1048(&self, v: f32) {
        self.st.borrow_mut().f1048 = v;
    }
    /// Current `f104c`.
    pub(crate) fn f104c(&self) -> f32 {
        self.st.borrow().f104c
    }
    /// Sets `f104c`.
    pub(crate) fn set_f104c(&self, v: f32) {
        self.st.borrow_mut().f104c = v;
    }
    /// Current `show_maps`.
    pub(crate) fn show_maps(&self) -> u8 {
        self.st.borrow().show_maps
    }
    /// Sets `show_maps`.
    pub(crate) fn set_show_maps(&self, v: u8) {
        self.st.borrow_mut().show_maps = v;
    }
    /// Current `tallest_building`.
    pub(crate) fn tallest_building(&self) -> f32 {
        self.st.borrow().tallest_building
    }
    /// Sets `tallest_building`.
    pub(crate) fn set_tallest_building(&self, v: f32) {
        self.st.borrow_mut().tallest_building = v;
    }
    /// Current `snow_overlay`.
    pub(crate) fn snow_overlay(&self) -> i32 {
        self.st.borrow().snow_overlay
    }
    /// Sets `snow_overlay`.
    pub(crate) fn set_snow_overlay(&self, v: i32) {
        self.st.borrow_mut().snow_overlay = v;
    }
    /// Current `snow_line`.
    pub(crate) fn snow_line(&self) -> f32 {
        self.st.borrow().snow_line
    }
    /// Sets `snow_line`.
    pub(crate) fn set_snow_line(&self, v: f32) {
        self.st.borrow_mut().snow_line = v;
    }
    /// Current `snow_high`.
    pub(crate) fn snow_high(&self) -> f32 {
        self.st.borrow().snow_high
    }
    /// Sets `snow_high`.
    pub(crate) fn set_snow_high(&self, v: f32) {
        self.st.borrow_mut().snow_high = v;
    }
    /// Current `snow_low`.
    pub(crate) fn snow_low(&self) -> f32 {
        self.st.borrow().snow_low
    }
    /// Sets `snow_low`.
    pub(crate) fn set_snow_low(&self, v: f32) {
        self.st.borrow_mut().snow_low = v;
    }
    /// Current `snow_fade`.
    pub(crate) fn snow_fade(&self) -> f32 {
        self.st.borrow().snow_fade
    }
    /// Sets `snow_fade`.
    pub(crate) fn set_snow_fade(&self, v: f32) {
        self.st.borrow_mut().snow_fade = v;
    }
    /// Current `f10d0`.
    pub(crate) fn f10d0(&self) -> u8 {
        self.st.borrow().f10d0
    }
    /// Sets `f10d0`.
    pub(crate) fn set_f10d0(&self, v: u8) {
        self.st.borrow_mut().f10d0 = v;
    }
    /// Current `cursor_xz`.
    pub(crate) fn cursor_xz(&self) -> [f32; 2] {
        self.st.borrow().cursor_xz
    }
    /// Sets `cursor_xz`.
    pub(crate) fn set_cursor_xz(&self, v: [f32; 2]) {
        self.st.borrow_mut().cursor_xz = v;
    }
    /// Sets `f10f0`.
    pub(crate) fn set_f10f0(&self, v: u32) {
        self.st.borrow_mut().f10f0 = v;
    }
}

use framework::x86::cvttss2si64;

/// `cosf`: the `x86_64` libm the original binds, emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::cosf;

/// Floor of `x` using the magic-number trick: adds 1.5 * 2^23 to `x - 0.5`, then subtracts the bit pattern 0x4b400000 to get the integer. Adds one when that result plus one still converts back to `x` exactly.
pub fn flash_floor(x: f32) -> u32 {
    let s = (-0.5f32 + x) + 12_582_912.0f32;
    let bits = s.to_bits();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_sub(0x4b3f_ffff);
    if x == (hi.cast_signed()).to_f32_lossy() { hi } else { lo }
}

/// Snow line height for a day of the year: `t = (day - 1) / 364`. In hemisphere 2 it is shifted by half a year, and it is wrapped back below 1 by subtracting 1 when it reaches 1.
/// The line moves between `low` and `high` along a cosine curve: `(high - low) * ((cos(t * 2pi) + 1) * 0.5) + low`.
pub fn snowline_height(day_of_year: u32, hemisphere: i32, high: f32, low: f32) -> f32 {
    let mut t = day_of_year.wrapping_sub(1).to_f32_lossy() / 364.0f32;
    if hemisphere == 2 {
        t += 0.5f32;
        if t > 1.0f32 {
            t += -1.0f32;
        }
    }
    let c = cosf(t * 6.283_185_5f32);
    (high - low) * f32::midpoint(c, 1.0f32) + low
}

/// Hashes an effect key by xor-ing its two 32-bit halves.
pub struct HashEffectKey;

impl LibcxxHash<EffectKey> for HashEffectKey {
    fn hash(key: &EffectKey) -> usize {
        (key.low ^ key.high) as usize
    }
}

/// Linearly interpolates a list of floats at position `p`: `i = flash_floor(p)` and `frac = p - i`. Returns `a[i] + frac * (a[i+1] - a[i])` when `frac > 0`, otherwise `a[i]`.
fn lerp_floats_at(a: &[f32], p: f32) -> f32 {
    let i = flash_floor(p);
    let mut frac = p - i.to_f32_lossy();
    let a0 = a[i as usize];
    if frac > 0.0f32 {
        frac *= a[i as usize + 1] - a0;
        a0 + frac
    } else {
        a0
    }
}

/// Interpolates a list of colours at parameter `t`. With more than one entry, `p = (n - 1) * t`, and each component is `frac * c[i+1] + (1 - frac) * c[i]` when `frac > 0`, otherwise `c[i]`. A single-entry list yields `c[0]`.
fn lerp_colors(c: &[Vector3], t: f32) -> Vector3 {
    let n = c.len().trunc::<u32>();
    if n == 1 {
        return c[0];
    }
    let p = n.wrapping_sub(1).to_f32_lossy() * t;
    let i = flash_floor(p);
    let frac = p - i.to_f32_lossy();
    let a = c[i as usize];
    if frac > 0.0f32 {
        let w = 1.0f32 - frac;
        let b = c[i as usize + 1];
        let (x0, y0, z0) = (a.x * w, a.y * w, w * a.z);
        Vector3 { x: b.x * frac + x0, y: b.y * frac + y0, z: frac * b.z + z0 }
    } else {
        a
    }
}

/// The alpha of `UpdateLightingTint`: `a[0]` with one entry, else [`lerp_floats_at`]`(t * (n-1))`.
fn lerp_alphas(a: &[f32], t: f32) -> f32 {
    let m = (a.len().trunc::<u32>()).wrapping_sub(1);
    if m == 0 { a[0] } else { lerp_floats_at(a, t * m.to_f32_lossy()) }
}

/// The lighting manager service, set when the 3D view is initialised. It is used without a null check.
fn sl_lighting_manager() -> Rc<dyn LightingManagerInterface> {
    ctx().try_lighting_manager().expect("SL::spLightingManager null (the original crashes)")
}

/// The 3D view window, set when the view is created, if it exists.
fn sl_view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// The renderer service is dereferenced without a null check by the ancillary start and stop paths.
/// Returns the terrain's view, or none when there is no terrain service.
pub(crate) fn sl_terrain_view() -> Option<Rc<dyn TerrainViewInterface>> {
    ctx().try_terrain()?.get_view()
}

fn sl_renderer() -> Rc<dyn Render3DInterface> {
    ctx().try_renderer().expect("SL::spRenderer null (the original crashes)")
}

/// `SL::spMS2` as MessageServer2Interface.
pub(crate) fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Gets overlay manager 0 from the terrain view. Null crashes the original.
fn overlay_manager(view: &dyn TerrainViewInterface) -> Rc<dyn OverlayManagerInterface> {
    view.get_overlay_manager(TerrainViewOverlayManagerType(0))
        .expect("GetOverlayManager(0) null (the original crashes)")
}

/// Sets the manager's global effect parameters on a particles effect.
/// Unlike the original game, the effect holds an `Rc` snapshot of the parameters rather than
/// a live pointer into the manager. [`EffectsManager::publish_global_params`] therefore
/// republishes them after every write to the global parameter block, before any effect reads them.
fn particles_set_global_params(e: &Rc<ParticlesEffect>, mgr: &EffectsManager) {
    e.set_global_params(Some(Rc::new(mgr.global_params_snapshot())));
}

/// Sets the vertex buffer extension on a particles effect.
fn particles_set_vertex_buffer_extension(e: &Rc<ParticlesEffect>, ext: &Rc<dyn Object>) {
    e.set_vertex_buffer_extension(Some(ext.clone()));
}

/// The cheat codes the manager handles. Init registers the effect code always, and the snow and heap-check codes only with debug functionality. Shutdown unregisters them, and `DoMessage` dispatches on them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum CheatCode {
    Snow = 0x4921_ff8d,
    Effect = 0x4921_ff8e,
    HeapCheck = 0x4921_ff8f,
}

impl CheatCode {
    /// The code of a cheat id, `None` for an id the manager does not register.
    pub fn from_id(id: u32) -> Option<Self> {
        [Self::Snow, Self::Effect, Self::HeapCheck].into_iter().find(|c| *c as u32 == id)
    }

    /// The string `RegisterCheatCode` takes with the id.
    pub fn name(self) -> &'static str {
        match self {
            Self::Effect => "Effect",
            Self::Snow => "Snow",
            Self::HeapCheck => "HeapCheck",
        }
    }
}

/// The notifications this manager subscribes to. Init adds them in the order listed, and Shutdown removes them.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::PostViewScroll,
    msg::ViewChanged,
    msg::EffectsTick,
    msg::QueryClick,
    msg::Daily,
    msg::CityPostInit,
    msg::CityInitB,
    msg::CityPreShutdown,
    msg::EffectsParsed,
    msg::OccupantInserted,
    msg::OccupantRemoved,
];

/// The pool teardown Shutdown repeats per effect type: Shutdown of every effect front to back
/// (the end re-read each step), Release back to front, the vector emptied.
fn shutdown_pool<T: ?Sized>(pool: &RefCell<Vec<Option<Rc<T>>>>, shut: impl Fn(&Rc<T>), release: impl Fn(&Rc<T>)) {
    let mut i = 0;
    loop {
        let e = match pool.borrow().get(i) {
            Some(e) => e.clone(),
            None => break,
        };
        if let Some(e) = e {
            shut(&e);
        }
        i += 1;
    }
    let v = std::mem::take(&mut *pool.borrow_mut());
    for e in v.iter().rev().flatten() {
        release(e);
    }
}

/// Shuts down a model-based particles effect.
fn model_based_shutdown(e: &Rc<ModelBasedParticlesEffectObj>) {
    e.shutdown();
}

/// Releases a model-based particles effect.
fn model_based_release(e: &Rc<ModelBasedParticlesEffectObj>) {
    e.base.base_release(e);
}

/// Adds a reference to a model-based particles effect, using the default reference counting.
fn model_based_add_ref(e: &Rc<ModelBasedParticlesEffectObj>) {
    e.base.base_add_ref();
}

/// Timer callback for the effects tick. Does nothing without the message service. Otherwise it posts a new standard message of type 0x697d01ed through the service's post call with `false`.
pub fn effects_tick_callback(_data: *mut std::ffi::c_void) {
    let Some(ms2) = sl_ms2() else { return };
    ms2.post(&msg::EffectsTick::default(), false);
}

/// The calls that occupant insertion and removal make into the game, beyond the manager and the occupant. [`SlOccupantMapsEnv`] is the game's implementation.
pub trait OccupantMapsEnv {
    /// Reports whether the occupant is a static building.
    fn is_static_building(&self, occ: &Rc<dyn OccupantInterface>) -> bool;
    /// Sets a value above terrain on the effect maps (`set_value_above_terrain`).
    fn set_value_above_terrain(&self, idx: u32, rect: &GridRect<i32>, value: f32, radius: u32);
    /// Resets the value to terrain on the effect maps (`reset_value_to_terrain`).
    fn reset_value_to_terrain(&self, idx: u32, rect: &GridRect<i32>);
    /// Gets the occupants by standard city cells from the occupant manager, into a list.
    fn occupants_in(&self, lo: &[i32; 2], hi: &[i32; 2], ty: u32, flags: u32) -> Vec<Rc<dyn OccupantInterface>>;
}

/// [`OccupantMapsEnv`] of the game: the manager's EffectMaps and `SL::spOccupantManager`.
pub struct SlOccupantMapsEnv(pub Rc<EffectMaps>);

impl OccupantMapsEnv for SlOccupantMapsEnv {
    fn is_static_building(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        is_static_building(occ)
    }
    fn set_value_above_terrain(&self, idx: u32, rect: &GridRect<i32>, value: f32, radius: u32) {
        self.0.set_value_above_terrain(idx, rect, value, radius);
    }
    fn reset_value_to_terrain(&self, idx: u32, rect: &GridRect<i32>) {
        self.0.reset_value_to_terrain(idx, rect);
    }
    fn occupants_in(&self, lo: &[i32; 2], hi: &[i32; 2], ty: u32, flags: u32) -> Vec<Rc<dyn OccupantInterface>> {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let om = ctx().try_occupant_manager().expect("SL::spOccupantManager null");
        om.get_occupants_by_standard_city_cells(&mut list, Some(lo), Some(hi), ty, flags);
        list
    }
}

/// Reads the bool property `id` from the holder into `out`. The return value says whether the property was read.
fn property_bool(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<bool> {
    let mut v = false;
    ::av_lib::property::PropertyHelp::get_property_value_bool(&**h, id, &mut v).then_some(v)
}

/// Without a property holder the occupant is not static, and neither is one whose holder has property 0x029244db.
/// Otherwise one of properties 0x27812821, 0x27812820, 0x27812822, 0x27812823 or 0x27812824 must be present, checked in that order.
/// A building occupant (interface 0x87dda3a9) is static. Any other occupant is static when bool property 0x8a5e5db8 is set.
pub fn is_static_building(occ: &Rc<dyn OccupantInterface>) -> bool {
    let Some(h) = occ.as_property_holder() else { return false };
    if h.has_property(0x0292_44db) {
        return false;
    }
    if !(h.has_property(0x2781_2821)
        || h.has_property(0x2781_2820)
        || h.has_property(0x2781_2822)
        || h.has_property(0x2781_2823)
        || h.has_property(0x2781_2824))
    {
        return false;
    }
    // This only tests whether the occupant implements the building interface. The returned reference is dropped at once.
    if occ.as_building_occupant().is_some() {
        return true;
    }
    property_bool(&h, 0x8a5e_5db8) == Some(true)
}

impl EffectsManager {
    /// Creates the manager with its base objects and a random generator seeded with 4357.
    /// The effect pools start empty. A block of 0x1d8 bytes after the first field is cleared. Zoom and one other field are -1, and one field is 5.
    /// The global parameters are {0, 1.0} with zero constants. Camera parameters and the callback timer are default-constructed. Two fields are 2.0, and the snow line starts as {-1, 512, 300, 600, 200}.
    pub fn new() -> Rc<Self> {
        let m = Rc::new_cyclic(|me| EffectsManager {
            maps_base: EffectMaps::new(),
            collection: EffectsCollection::new(),
            initialized: Cell::new(0),
            st: RefCell::new(EffectsManagerState {
                update_enabled: 0,
                ignore_occupants: 0,
                deferred_activation: 0,
                anim_time_us: 0,
                anim_time_s: 0.0,
                reset_flag: 0,
                lod_level: 5,
                lod_current: 0,
                lod_previous: -1,
                running_effect_count: 0,
                drawn_particle_systems: 0,
                started_decal_count: 0,
                density_bits: 0,
                density_blend: 1.0,
                wind: [0.0; 3],
                camera_zoom_height: 0.0,
                particle_size_cap: 0.0,
                flash_duration: 2.0,
                flash_t: 0.0,
                flash_rate: 0.0,
                flash_positional: 0,
                flash_pos: [0.0; 2],
                flash_radius: 0.0,
                f1040: 2.0,
                f1048: 0.0,
                f104c: 0.0,
                show_maps: 0,
                tallest_building: 0.0,
                snow_overlay: -1,
                snow_line: 512.0,
                snow_high: 300.0,
                snow_low: 600.0,
                snow_fade: 200.0,
                f10d0: 0,
                cursor_xz: [0.0; 2],
                f10f0: 0,
            }),
            settled: RefCell::default(),
            random: RefCell::new(RandomSuper::new(4357)),
            weather_sim: RefCell::new(None),
            visual_effects: RefCell::new(Vec::new()),
            free_visual: RefCell::new(Vec::new()),
            active_visual: RefCell::new(Vec::new()),
            free_visual_slots: RefCell::new(Vec::new()),
            decal_effects: RefCell::new(Vec::new()),
            active_decals: RefCell::new(Vec::new()),
            free_decals: RefCell::new(Vec::new()),
            particles_effects: RefCell::new(Vec::new()),
            active_particles: RefCell::new(Vec::new()),
            free_particles: RefCell::new(Vec::new()),
            dynamic_particle_effects: RefCell::new(Vec::new()),
            active_dynamic: RefCell::new(Vec::new()),
            free_dynamic: RefCell::new(Vec::new()),
            model_based_effects: RefCell::new(Vec::new()),
            active_model_based: RefCell::new(Vec::new()),
            free_model_based: RefCell::new(Vec::new()),
            geometry_sourced_effects: RefCell::new(Vec::new()),
            active_geometry_sourced: RefCell::new(Vec::new()),
            free_geometry_sourced: RefCell::new(Vec::new()),
            file_parser: RefCell::new(None),
            effects_parser: RefCell::new(None),
            zoom: Cell::new(-1),
            lod_offset: Cell::new(0),
            particle_count: Cell::new(0),
            camera_params: RefCell::new(CameraParams::new()),
            tick_timer: RefCell::new(None),
            effect_key_map: RefCell::new(UnorderedMap::new()),
            trigger_map: RefCell::new(UnorderedMap::new()),
            flash_colors: RefCell::new(Vec::new()),
            flash_alphas: RefCell::new(Vec::new()),
            flash_add_state: RefCell::new(PackedRenderStateBits::default()),
            flash_sub_state: RefCell::new(PackedRenderStateBits::default()),
            tint_colors: RefCell::new(Vec::new()),
            tint_alphas: RefCell::new(Vec::new()),
            f1050: RefCell::new(None),
            f1058: RefCell::new(None),
            effect_maps: RefCell::new(None),
            sorted_particles: RefCell::new(Vec::new()),
            f1088: RefCell::new(Vec::new()),
            cheat_effects: RefCell::new(Vec::new()),
            renderer: RefCell::new(None),
            f10e8: RefCell::new(None),
            visual_keys: RefCell::new(framework::collections::HashMap::default()),
            me: me.clone(),
        });
        THREAD_STATE.with(|tls| tls.managers.publish(&m));
        m
    }

    /// The effects manager behind any interface handle to it, read from this crate's typed slot:
    /// effect resources merge into the manager's own collection. None for an object this crate
    /// did not create (a test double).
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<EffectsManager>> {
        THREAD_STATE.with(|tls| tls.managers.get(handle))
    }

    /// Creates the two flash materials. The first is packed with render state (1, 0, 0, 0, 1, 0, 0, -1, 4, 1, -1, -1, -1, -1.0). The second is packed the same way with the values 8 and 5.
    pub fn create_flash_materials(&self) {
        self.flash_add_state
            .borrow_mut()
            .pack_render_state(true, false, false, false, true, 0, false, -1, 4, 1, -1, -1.0, -1, -1);
        self.flash_sub_state
            .borrow_mut()
            .pack_render_state(true, false, false, false, true, 0, false, -1, 8, 5, -1, -1.0, -1, -1);
    }

    /// Shuts the manager down. The object is freed when its last reference is dropped.
    pub fn final_release(&self) -> u32 {
        self.shutdown();
        0
    }

    /// Advances the effects animation by `dt`. See [`Self::do_animation_tick_with`]. The cursor position comes from the window manager service (`av_win::services::wm()`), which is read without a null check.
    pub fn do_animation_tick(&self, dt: u32) {
        self.do_animation_tick_with(dt, || {
            av_win::services::wm().expect("cIGZWinMgr service 0xa417445e (not checked)").get_cursor_screen_position()
        });
    }

    /// Runs one animation tick with the cursor query injected. With a simulator available, the step
    /// is dt scaled by the animation time dilation, truncated to a whole number. `anim_time_us`
    /// grows by the step, and `anim_time_s` is `anim_time_us` times 1e-6, as a float. The cursor
    /// ray is then passed to every started active effect: when its flags have 0x20 it sets vector
    /// parameter 9 to the origin and direction of the ray, then it applies the effect with the step
    /// in seconds. The active list is read again after each effect, as the original.
    pub fn do_animation_tick_with(&self, dt: u32, cursor: impl FnOnce() -> (i32, i32)) {
        let mut dt = dt;
        if let Some(sim) = ctx().try_simulator() {
            let d = sim.get_animation_time_dilation();
            dt = cvttss2si64(dt.to_f32_lossy() * d).trunc::<u32>();
        }
        let t = self.anim_time_us().wrapping_add(dt);
        self.set_anim_time_us(t);
        self.set_anim_time_s((f64::from(t) * 1e-6).to_f32_lossy());
        let (x, y) = cursor();
        let mut origin = [0.0f32; 3];
        let mut dir = [0.0f32; 3];
        // Converts a viewport position to a ray through the view utilities service, which is used without a null check.
        ctx().view_utilities().viewport_position_to_ray(x, y, &mut origin, &mut dir);
        if self.active_visual.borrow().is_empty() {
            return;
        }
        let secs = (f64::from(dt) * 1e-6).to_f32_lossy();
        let ray = [Vector3 { x: origin[0], y: origin[1], z: origin[2] }, Vector3 { x: dir[0], y: dir[1], z: dir[2] }];
        let mut i = 0usize;
        loop {
            let idx = self.active_visual.borrow()[i];
            let e = self.visual_effect(idx);
            if e.is_started() {
                if u64::from(e.description_flags()) & crate::visual_effect::effect_flags::APPLY_CURSOR != 0 {
                    e.set_vector_params(VisualEffectParamType(9), &ray);
                }
                e.apply_effect(secs);
            }
            i += 1;
            if self.active_visual.borrow().len() <= i {
                break;
            }
        }
    }

    fn visual_effect(&self, idx: i32) -> Rc<dyn ManagedVisualEffect> {
        self.visual_effects.borrow()[idx.wrap::<usize>()]
            .clone()
            .expect("null cSC4VisualEffect in the pool (the original crashes)") as Rc<dyn ManagedVisualEffect>
    }

    /// Called when the camera rotates. Each active effect with flag 1 has its source transform set again.
    pub fn do_rotation_changed(&self) {
        let mut i = 0usize;
        while i < self.active_visual.borrow().len() {
            let e = self.visual_effect(self.active_visual.borrow()[i]);
            if u64::from(e.description_flags()) & crate::visual_effect::effect_flags::VIEW_RELATIVE != 0 {
                let t = e.source_transform();
                e.set_source_transform(&t);
            }
            i += 1;
        }
    }

    /// Updates the snow line overlay. Does nothing when the overlay is not set (id -1) or when there is no terrain view.
    /// Computes [`snowline_height`] from the current day of year and hemisphere. The new height is applied only if it moved more than 8 from the last applied height.
    /// When applied, the height is stored, and the overlay manager's height map parameters are set with the overlay id, the stored second parameter, and the new height.
    pub fn update_snowline(&self) {
        self.update_snowline_with(
            sl_terrain_view,
            || {
                let date =
                    ctx().try_simulator().expect("SL::spSimulator null").get_sim_date().expect("GetSimDate null");
                let day = date.day_of_year();
                (day, ctx().try_city().expect("SL::spCity null").get_world_hemisphere())
            },
            |view, id, fade, line| overlay_manager(&**view).set_height_map_params(id, fade, line),
        );
    }

    /// Snow line update with the services passed in as closures. `view` gives the terrain view. `date` gives the day of year and hemisphere, read in that order and only when a view exists. `set_params` sets the height map parameters on overlay manager 0.
    pub fn update_snowline_with<V>(
        &self,
        view: impl FnOnce() -> Option<V>,
        date: impl FnOnce() -> (u32, i32),
        set_params: impl FnOnce(&V, u32, f32, f32),
    ) {
        if self.snow_overlay() == -1 {
            return;
        }
        let Some(view) = view() else { return };
        let (day, hemisphere) = date();
        let h = snowline_height(day, hemisphere, self.snow_high(), self.snow_low());
        let delta = h - self.snow_line();
        let mag = if delta < 0.0 { -delta } else { delta };
        if mag > 8.0 {
            self.set_snow_line(h);
            set_params(&view, self.snow_overlay().cast_unsigned(), self.snow_fade(), self.snow_line());
        }
    }

    /// Called when an occupant is inserted. Does nothing without the effect maps or when the maps' flag is set.
    /// For a static building, raises map 1 over its city cells (x2, y2 + 1) to its height. The height is the bounding box max.y - min.y, with the box starting at {1,1,1} and {0,0,0}. The radius is 2.
    /// The tallest max.y seen is kept in a separate field. Always returns false.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let Some(maps) = self.effect_maps.borrow().clone() else { return false };
        self.do_occupant_inserted_with(occ, &SlOccupantMapsEnv(maps))
    }

    /// `do_occupant_inserted_with` takes the effect maps, the `IsStaticBuilding` check and the occupant manager from [`OccupantMapsEnv`]; `effect_maps` still decides whether there are maps (the null test comes first).
    pub fn do_occupant_inserted_with(&self, occ: &Rc<dyn OccupantInterface>, env: &dyn OccupantMapsEnv) -> bool {
        if self.effect_maps.borrow().is_none() {
            return false;
        }
        if self.ignore_occupants() != 0 {
            return false;
        }
        if !env.is_static_building(occ) {
            return false;
        }
        let mut min = [1.0f32, 1.0, 1.0];
        let mut max = [0.0f32, 0.0, 0.0];
        occ.get_bounding_box(&mut min, &mut max);
        let height = max[1] - min[1];
        let mut r = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut r);
        r.x2 = r.x2.wrapping_add(1);
        r.y2 = r.y2.wrapping_add(1);
        env.set_value_above_terrain(1, &r, height, 2);
        if max[1] > self.tallest_building() {
            self.set_tallest_building(max[1]);
        }
        false
    }

    /// Calls `DoOccupantInserted` on the manager and returns true.
    pub fn insert_occupant_iteration_function(occ: &Rc<dyn OccupantInterface>, mgr: &EffectsManager) -> bool {
        mgr.do_occupant_inserted(occ);
        true
    }

    /// Runs like `DoOccupantInserted` up to the static building test. Then the bounding box is computed (currently unused), the city cells grown by {-2, -2, +3, +3} reset map 1 to the terrain, and the occupants of type 0x278128a0 in those cells, grown by 2 more, are inserted again.
    /// The return value is always false.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let Some(maps) = self.effect_maps.borrow().clone() else { return false };
        self.do_occupant_removed_with(occ, &SlOccupantMapsEnv(maps))
    }

    /// `do_occupant_removed_with` takes its services from [`OccupantMapsEnv`].
    pub fn do_occupant_removed_with(&self, occ: &Rc<dyn OccupantInterface>, env: &dyn OccupantMapsEnv) -> bool {
        if self.effect_maps.borrow().is_none() {
            return false;
        }
        if self.ignore_occupants() != 0 {
            return false;
        }
        if !env.is_static_building(occ) {
            return false;
        }
        let mut min = [1.0f32, 1.0, 1.0];
        let mut max = [0.0f32, 0.0, 0.0];
        occ.get_bounding_box(&mut min, &mut max);
        let mut c = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut c);
        let r = GridRect::<i32> {
            x1: c.x1.wrapping_sub(2),
            y1: c.y1.wrapping_sub(2),
            x2: c.x2.wrapping_add(3),
            y2: c.y2.wrapping_add(3),
        };
        env.reset_value_to_terrain(1, &r);
        let lo = [r.x1.wrapping_sub(2), r.y1.wrapping_sub(2)];
        let hi = [r.x2.wrapping_add(2), r.y2.wrapping_add(2)];
        let list = env.occupants_in(&lo, &hi, 0x2781_28a0, 0xffff_ffff);
        for o in &list {
            self.do_occupant_inserted_with(o, env);
        }
        false
    }

    /// Does nothing without the terrain view. Off removes the overlay when there is one. On adds the height map 0x07f94207 when there is none, resets the related state value and runs `UpdateSnowline`.
    pub fn set_snowline_state(&self, on: bool) {
        let Some(view) = sl_terrain_view() else { return };
        let mgr = overlay_manager(&*view);
        let id = self.snow_overlay();
        if !on {
            if id == -1 {
                return;
            }
            mgr.remove_overlay(id.cast_unsigned());
            self.set_snow_overlay(-1);
            return;
        }
        if id == -1 {
            self.set_snow_overlay(mgr.add_height_map(SNOWLINE_HEIGHT_MAP));
        }
        self.set_snow_line(0.0);
        self.update_snowline();
    }

    /// Parses arguments 1..3 as floats (strtod) into the snow parameters. With no arguments the overlay toggles; otherwise it turns on. Returns true.
    pub fn do_snow_cheat(&self, cmd: &CmdLine) -> bool {
        let arg = |i: usize| (::sound::hitres::text::strtod(cmd.argv(i).unwrap_or("").as_bytes())).to_f32_lossy();
        if cmd.argc() >= 2 {
            self.set_snow_high(arg(1));
        }
        if cmd.argc() >= 3 {
            self.set_snow_low(arg(2));
        }
        if cmd.argc() >= 4 {
            self.set_snow_fade(arg(3));
        }
        let on = if cmd.argc() <= 1 { self.snow_overlay() == -1 } else { true };
        self.set_snowline_state(on);
        true
    }

    /// Clears the effect counter, sets the related flag to 1, and stops every active effect that only the manager still holds (reference count 1).
    pub fn kill_orphaned_effects(&self) {
        self.set_running_effect_count(0);
        self.set_deferred_activation(1);
        let mut i = 0usize;
        while i < self.active_visual.borrow().len() {
            let e = self.visual_effect(self.active_visual.borrow()[i]);
            if pooled_ref_count(&e) == 1 {
                e.stop(VisualEffectTransitionType(1));
            }
            i += 1;
        }
    }

    /// Dispatches on the first argument:
    /// - "kill": runs `kill_orphaned_effects`; "showMaps": toggles the map display flag; "clearMaps": clears the effect maps (not null-checked). Returns true.
    /// - "save": enables resource saving on the parser and parses the effect files. On success the 3D view's error report is set to empty; otherwise it is set to the parser's error string. Returns true.
    /// - "load": fetches the private effects resource (result not null-checked), begins a collection, adds the resource to the manager's collection, ends the collection and releases the resource. Returns true.
    /// - "prop": looks up the prop occupant visual effect class. With one: sets the effect type (argument 1, or "pothole"); the position comes from arguments 2 and 3 or the cursor, with terrain altitude as y; sets the occupant position, inserts it into the occupant manager, starts the effect (true) and releases it. Returns true.
    /// - Otherwise: an effect by name goes into slot `n` of the visual effect slots. A leading digit sets `n = atoi(argument 0)` and that argument is removed. An effect already in the slot is stopped first: Stop(1) with no arguments or when argument 0 starts with "softStop", otherwise Stop(0) and argument 0 is removed. A slot past the end resizes the vector to `n + 1`. With no name argument the result is false. An unknown name sets "No such effect" as the 3D view's error. Otherwise the effect is created in the slot; on success, with 5 or more arguments the four arguments 1..4 (each parsed as a float and truncated to int) become float params 12; with 4 arguments a source transform is set to identity at the position from arguments 1..3; otherwise the effect is placed at (x, altitude(x, z) + 4, z), with x and z from arguments 1 and 2 or the cursor. Then it is started with transition 0 and the 3D view's error is cleared. Returns true.
    ///   An empty error report is the empty string here, since the interface takes `&str`.
    pub fn do_effect_cheat(&self, cmd: &mut CmdLine) -> bool {
        let atof = |cmd: &CmdLine, i: usize| ::sound::hitres::text::strtod(cmd.argv(i).unwrap_or("").as_bytes());
        let view = || ctx().try_view3d();
        let mut idx: i32 = 0;
        if cmd.argc() > 0 {
            let a0 = cmd.argv(0).unwrap_or("").to_owned();
            match a0.as_str() {
                "kill" => {
                    self.kill_orphaned_effects();
                    return true;
                }
                "save" => {
                    let ep: Rc<dyn av_iface::EffectsParserInterface> =
                        self.effects_parser.borrow().clone().expect("+0xeb8 null (the original crashes)");
                    ep.enable_resource_saving();
                    let fp = self.file_parser.borrow().clone().expect("+0xeb0 null (the original crashes)");
                    if fp.parse_files() {
                        if let Some(v) = view() {
                            v.set_error_report_string("");
                        }
                    } else {
                        let err = fp.error_string();
                        if let Some(v) = view() {
                            v.set_error_report_string(&err);
                        }
                    }
                    return true;
                }
                "load" => {
                    let key = PersistResourceKey { type_id: 0xea51_18b0, group_id: 0xea51_18b1, instance_id: 1 };
                    let rm = ctx().try_rm().expect("SL::spRM is null");
                    let mut out = None;
                    rm.get_private_resource(&key, IID_EFFECTS_RESOURCE, &mut out, 0, None);
                    let res = out
                        .and_then(|f| f.role::<dyn EffectsResourceInterface>())
                        .expect("DoEffectCheat load: no effects resource (the original calls through null)");
                    self.begin_collection();
                    // Adds the resource to the manager's collection (`collection`).
                    crate::effects_resource::EffectsResource::concrete(&res)
                        .expect("cISC4EffectsResource of another class")
                        .add_to_collection_of(&self.collection);
                    self.end_collection();
                    drop(res);
                    return true;
                }
                "showMaps" => {
                    self.set_show_maps(self.show_maps() ^ 1);
                    return true;
                }
                "clearMaps" => {
                    let maps =
                        self.effect_maps.borrow().clone().expect("effectMaps (+0x1060) null (the original crashes)");
                    maps.clear_maps();
                    return true;
                }
                "prop" => {
                    let Some(prop) =
                        ctx().create::<dyn PropOccupantVisualEffectInterface>(CLSID_PROP_OCCUPANT_VISUAL_EFFECT)
                    else {
                        return true;
                    };
                    if cmd.argc() >= 2 {
                        prop.set_effect_type_name(cmd.argv(1).unwrap_or(""));
                    } else {
                        prop.set_effect_type_name("pothole");
                    }
                    let tm = ctx().try_terrain_map().expect("SL::spTerrainMap is null");
                    let (x, z) = if cmd.argc() >= 4 {
                        (atof(cmd, 2).to_f32_lossy(), atof(cmd, 3).to_f32_lossy())
                    } else {
                        let c = self.cursor_xz();
                        (c[0], c[1])
                    };
                    let y = tm.get_altitude(x, z);
                    let pos = [x, y, z];
                    prop.as_occupant().expect("AsOccupant").set_position(&pos);
                    let om = ctx().try_occupant_manager().expect("SL::spOccupantManager is null");
                    om.insert_occupant(prop.as_occupant().as_ref(), 0);
                    prop.start_effect(true);
                    drop(prop);
                    return true;
                }
                _ => {}
            }
            let b = a0.as_bytes();
            if !b.is_empty() && (b[0].cast_signed()) >= 0 && b[0].is_ascii_digit() {
                idx = ::sound::radio::libc::atoi(&a0);
                cmd.erase_argument(0);
            }
        }
        let n = i64::from(idx).cast_unsigned();
        let len = self.cheat_effects.borrow().len() as u64;
        if len > n {
            let e = self.cheat_effects.borrow()[n.wrap::<usize>()].clone();
            if let Some(e) = e {
                if cmd.argc() > 0 {
                    if cmd.argv(0).unwrap_or("").as_bytes().starts_with(b"softStop") {
                        e.stop(VisualEffectTransitionType(1));
                    } else {
                        e.stop(VisualEffectTransitionType(0));
                        cmd.erase_argument(0);
                    }
                } else {
                    e.stop(VisualEffectTransitionType(1));
                }
            }
        } else {
            let size = i64::from(idx.wrapping_add(1));
            let size =
                usize::try_from(size).expect("DoEffectCheat: negative effect slot (the original's resize fails)");
            self.cheat_effects.borrow_mut().resize(size, None);
        }
        if cmd.argc() == 0 {
            return false;
        }
        let name = cmd.argv(0).unwrap_or("").to_owned();
        if !EffectsManagerInterface::has_visual_effect(self, &name) {
            if let Some(v) = view() {
                v.set_error_report_string("No such effect");
            }
            return true;
        }
        let old = self.cheat_effects.borrow_mut()[n.wrap::<usize>()].take();
        drop(old);
        let mut out = None;
        let ok = EffectsManagerInterface::create_visual_effect_by_name(self, &name, &mut out);
        self.cheat_effects.borrow_mut()[n.wrap::<usize>()] = out.clone();
        if !ok {
            return true;
        }
        let e = out.expect("CreateVisualEffect succeeded without an effect");
        if cmd.argc() >= 5 {
            let p: Vec<f32> = (1..5).map(|i| cvttsd2si(atof(cmd, i)).to_f32_lossy()).collect();
            e.set_float_params(VisualEffectParamType(12), &p);
        } else {
            let mut t = cheat_identity_transform();
            let (x, y, z) = if cmd.argc() >= 4 {
                (atof(cmd, 1).to_f32_lossy(), atof(cmd, 2).to_f32_lossy(), atof(cmd, 3).to_f32_lossy())
            } else {
                let (x, z) = if cmd.argc() >= 3 {
                    (atof(cmd, 1).to_f32_lossy(), atof(cmd, 2).to_f32_lossy())
                } else {
                    let c = self.cursor_xz();
                    (c[0], c[1])
                };
                let tm = ctx().try_terrain_map().expect("SL::spTerrainMap is null");
                (x, tm.get_altitude(x, z) + 4.0f32, z)
            };
            t.trans_scale[0] = x;
            t.trans_scale[1] = y;
            t.trans_scale[2] = z;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
            e.set_source_transform(&t);
        }
        e.start(VisualEffectTransitionType(0));
        if let Some(v) = view() {
            v.set_error_report_string("");
        }
        true
    }

    /// Advances the flash timer by `dt` times the fade rate. Once past 1 the rate is zeroed and nothing is drawn.
    /// The color is the lerp of the start colors at `(n - 1) * t` and the alpha is the lerp of the start alphas at `(m - 1) * t` ([`flash_floor`]). A positional flash scales the alpha by `1 - d^2 / (radius * camera scale)^2` (nothing when negative) and by 0.6 per zoom level below 4. A negative alpha draws `(color - white) * a, -a` with one blend mode; otherwise it draws `color, min(a, 1)` with the other, over the whole viewport.
    pub fn draw_screen_flashes(&self, dc: &mut dyn FlashDrawContext, dt: f32) {
        let t = dt * self.flash_rate() + self.flash_t();
        self.set_flash_t(t);
        if t > 1.0f32 {
            self.set_flash_rate(0.0);
            return;
        }
        let (col, z) = {
            let c = self.flash_colors.borrow();
            let n = c.len().trunc::<u32>();
            if n == 1 {
                ([c[0].x, c[0].y], c[0].z)
            } else {
                let m = n.wrapping_sub(1);
                let p = m.to_f32_lossy() * t;
                let i = flash_floor(p);
                let frac = p - i.to_f32_lossy();
                if frac > 0.0f32 {
                    let w = 1.0f32 - frac;
                    let a = c[i as usize];
                    let b = c[i as usize + 1];
                    let x0 = w * a.x;
                    let y0 = w * a.y;
                    let z0 = w * a.z;
                    ([frac * b.x + x0, frac * b.y + y0], frac * b.z + z0)
                } else {
                    let a = c[i as usize];
                    ([a.x, a.y], a.z)
                }
            }
        };
        let mut alpha = {
            let al = self.flash_alphas.borrow();
            let m = (al.len().trunc::<u32>()).wrapping_sub(1);
            if m == 0 {
                al[0]
            } else {
                let p = t * m.to_f32_lossy();
                let i = flash_floor(p);
                let mut frac = p - i.to_f32_lossy();
                if frac > 0.0f32 {
                    let a0 = al[i as usize];
                    let d = al[i as usize + 1] - a0;
                    frac *= d;
                    a0 + frac
                } else {
                    al[i as usize]
                }
            }
        };
        let mut l52 = alpha;
        if self.flash_positional() != 0 {
            let pos = self.flash_pos();
            let dz = pos[1] - dc.camera_f3ec();
            let dx = pos[0] - dc.camera_f3e4();
            let d2 = dx * dx + dz * dz;
            let r = self.flash_radius() * dc.camera_f158();
            let mut f = 1.0f32 - d2 / (r * r);
            if f < 0.0f32 {
                return;
            }
            let zoom = self.zoom.get();
            let mut k = 4i32;
            while k > zoom {
                f *= 0.6f32;
                k -= 1;
            }
            alpha *= f;
            l52 = alpha;
        }
        let (mut w, mut h) = (0i32, 0i32);
        dc.driver_viewport_size(&mut w, &mut h);
        let rect = [0, 0, w, h];

        let (rgba, state) = if alpha >= 0.0f32 {
            let a = if alpha < 1.0f32 { l52 } else { 1.0f32 };
            ([col[0], col[1], z, a], *self.flash_add_state.borrow())
        } else {
            let white = [1.0f32, 1.0, 1.0];
            (
                [(col[0] - white[0]) * alpha, (col[1] - white[1]) * alpha, (z - white[2]) * alpha, -alpha],
                *self.flash_sub_state.borrow(),
            )
        };
        dc.set_render_state(&state);
        dc.driver_fill_rect(&rect, &rgba, 0, 1);
    }

    /// The GDR `create_effect` handler. The entry context, found through the entry ID of the key, is the manager that `Init` registered, stored as a `*const EffectsManager`. See [`Self::s_create_effect_by`].
    pub fn s_create_effect(
        key: *mut std::ffi::c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        Self::s_create_effect_by(key, input, output, reg, |ctx| {
            // SAFETY: the context is the `this` Init registers with AddValue; Shutdown removes the
            // entry before the manager goes away.
            Some(unsafe { &*(ctx as *const EffectsManager) } as &dyn EffectsManagerInterface)
        })
    }

    /// The context-to-manager cast is given here; `ctx` is never null in this path.
    /// With a manager: argument 0 is read as a string and arguments 1..3 as floats into x, y, z (zeroed first). It creates a visual effect by that name. On success it sets the source transform to flags {1, 1}, identity rotation, translation (x, y, z) and scale 1.0, then starts the effect with transition 0. The output parameter 1 is set to a boolean variant holding the result, the effect is released, and the function returns true (always).
    pub fn s_create_effect_by<'a>(
        key: *mut std::ffi::c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
        manager: impl FnOnce(*mut std::ffi::c_void) -> Option<&'a dyn EffectsManagerInterface>,
    ) -> bool {
        let entry = reg.get_entry_id_value(key);
        let ctx = reg.get_entry_context(entry);
        let mut effect: Option<Rc<dyn VisualEffectInterface>> = None;
        let mut ok = false;
        if let Some(mgr) = if ctx.is_null() { None } else { manager(ctx) } {
            let input = input.expect("cIGZCommandParameterSet of input null (the original crashes)");
            let param = |i: u32| input.index(i).expect("null parameter (the original crashes)");
            let mut name = EngineString::new();
            // x, y and z start at zero before the reads.
            let (mut x, mut y, mut z) = (0.0f32, 0.0f32, 0.0f32);
            param(0).get_val_string(&mut name);
            param(1).get_val_float32(&mut x);
            param(2).get_val_float32(&mut y);
            param(3).get_val_float32(&mut z);
            if mgr.create_visual_effect_by_name(name.to_char(), &mut effect) {
                let e = effect.as_ref().expect("CreateVisualEffect true with a null effect (the original crashes)");
                // The default transform has both leading flags set to 1, rotation from zero with 1.0 on its diagonal, translation x, y, z, and scale 1.0.
                let mut t = Transform { generation: 1, flags: 1, ..Transform::default() };
                t.rot.rows[0].x = 1.0;
                t.rot.rows[1].y = 1.0;
                t.rot.rows[2].z = 1.0;
                t.trans_scale = [x, y, z, 1.0];
                e.set_source_transform(&t);
                e.start(VisualEffectTransitionType(0));
                ok = true;
            }
        }
        let v = ::av_lib::property::VariantCom::new();
        // Makes a boolean variant (type 1) holding the flag.
        v.set_val_bool(ok);
        output.expect("cIGZCommandParameterSet of output null (the original crashes)").set_parameter(1, &v);
        drop(effect);
        true
    }

    /// `pick` always returns false.
    pub fn pick(&self, _a: &Vector3, _b: &Vector3, _dc: Option<&DrawContext>, _t: Option<&mut [f32; 3]>) -> bool {
        false
    }

    /// The global effect parameters that the particles effects point to (`global_params_snapshot`).
    /// Word by word: the first word is the raw field, then the wind, then one unused word (0), then
    /// the camera parameters (a list, with no float meaning: 0), then the camera parameter words,
    /// then `ff20` and the word after it.
    pub fn global_params_snapshot(&self) -> GlobalEffectParams {
        let mut f14 = [0.0f32; 12];
        let cp = self.camera_params.borrow();
        for (k, w) in cp.raw_words.iter().enumerate() {
            f14[7 + k] = f32::from_bits(*w);
        }
        f14[11] = self.camera_zoom_height();
        let w = self.wind();
        GlobalEffectParams {
            rate_scale: f32::from_bits(self.density_bits()),
            size_scale: self.density_blend(),
            wind_x: w[0],
            wind_y: w[1],
            wind_z: w[2],
            unused_14: f14,
            size_cap: self.particle_size_cap(),
        }
    }

    /// Pushes the global params snapshot to every particle effect in the three pools. Called after every write to the global parameter fields.
    pub fn publish_global_params(&self) {
        let g = Rc::new(self.global_params_snapshot());
        for e in self.particles_effects.borrow().iter().flatten() {
            e.set_global_params(Some(g.clone()));
        }
        for e in self.model_based_effects.borrow().iter().flatten() {
            e.base.effect.set_global_params(Some(g.clone()));
        }
        for e in self.geometry_sourced_effects.borrow().iter().flatten() {
            e.effect().set_global_params(Some(g.clone()));
        }
    }

    /// The manager as its message target.
    fn as_target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4EffectsManager outside its Rc") as TargetRef
    }

    /// Advances the lighting tint using the lighting manager; see [`Self::update_lighting_tint_with`].
    pub fn update_lighting_tint(&self, dt: f32) {
        self.update_lighting_tint_with(dt, &*sl_lighting_manager());
    }

    /// Updates the lighting tint with the lighting manager given. `f1048` += dt * `f104c`; past 1
    /// the rate is zeroed and the tint is reset; else the tint is set with the color of
    /// `tint_colors` ([`lerp_colors`]) and the alpha of `tint_alphas` ([`lerp_alphas`]) at that
    /// progress.
    pub fn update_lighting_tint_with(&self, dt: f32, lm: &dyn LightingManagerInterface) {
        let t = dt * self.f104c() + self.f1048();
        self.set_f1048(t);
        if t > 1.0f32 {
            self.set_f104c(0.0);
            lm.reset_lighting_tint();
            return;
        }
        let color = lerp_colors(&self.tint_colors.borrow(), t);
        let alpha = lerp_alphas(&self.tint_alphas.borrow(), t);
        lm.set_lighting_tint(&color, alpha);
    }

    /// Returns false for a null or empty name. Otherwise lowercases the name (C locale) into the collection's key scratch buffer and looks it up in the effect name index.
    pub fn has_visual_effect_impl(&self, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        let mut st = self.collection.s.borrow_mut();
        st.key.clear();
        st.key.push_str(name);
        st.key.make_ascii_lowercase();
        let st = &*st;
        st.effect_index.get_all(st.key.as_str()).next().is_some()
    }

    /// With the message service present, removes every message trigger's type from notifications. Clears the binding and trigger maps, then runs the base collection's begin.
    pub fn begin_collection(&self) {
        if let Some(ms2) = sl_ms2() {
            let mut i = 0usize;
            loop {
                let ty = {
                    let st = self.collection.s.borrow();
                    if i >= st.triggers.len() {
                        break;
                    }
                    st.triggers[i].trigger_id
                };
                ms2.remove_notification(&self.as_target(), ty);
                i += 1;
            }
        }
        self.effect_key_map.borrow_mut().clear();
        self.trigger_map.borrow_mut().clear();
        self.collection.begin_collection();
    }

    /// Runs the base end. Copies the collection's camera params into the manager's copy. Sets the camera entry at `(n - 1) * (zoom * 0.25)` via [`lerp_floats_at`] (zoom from the view utilities), or uses its first entry.
    /// Inserts each binding's effects (found by name, in list order, unique) into the binding map under the binding's key, and records each trigger's index by trigger type. With the message service, adds every trigger type to notifications.
    pub fn end_collection(&self) {
        self.collection.end_collection();
        {
            let st = self.collection.s.borrow();
            let mut cp = self.camera_params.borrow_mut();
            cp.zoom_heights = st.camera.zoom_heights.clone();
            cp.raw_words = st.camera.raw_words;
        }
        let v = {
            let cp = self.camera_params.borrow();
            let m = (cp.zoom_heights.len().trunc::<u32>()).wrapping_sub(1);
            if m != 0 {
                // Zoom comes from the view utilities' zoom-and-rotation query.
                let zoom = ctx().view_utilities().zoom();
                let p = m.to_f32_lossy() * (zoom.to_f32_lossy() * 0.25f32);
                lerp_floats_at(&cp.zoom_heights, p)
            } else {
                cp.zoom_heights[0]
            }
        };
        self.set_camera_zoom_height(v);
        self.publish_global_params();
        {
            let st = self.collection.s.borrow();
            let mut map = self.effect_key_map.borrow_mut();
            for (name, key) in &st.bindings {
                for &idx in st.effect_index.get_all(name.as_str()) {
                    map.insert(*key, idx);
                }
            }
            let mut tm = self.trigger_map.borrow_mut();
            for (i, t) in st.triggers.iter().enumerate() {
                *tm.get_or_insert_with(t.trigger_id, || 0) = i.trunc::<i32>();
            }
        }
        let Some(ms2) = sl_ms2() else { return };
        let mut i = 0usize;
        loop {
            let ty = {
                let st = self.collection.s.borrow();
                if i >= st.triggers.len() {
                    break;
                }
                st.triggers[i].trigger_id
            };
            ms2.add_notification(&self.as_target(), ty);
            i += 1;
        }
    }

    /// Formats the effect counters into a string: active count, pool sizes, decal list sizes, particle, model-based and geometry-sourced list sizes summed, and the density as a float. List sizes are printed as 32-bit integers (their low dword).
    pub fn stats_string(&self) -> String {
        let n = |v: &RefCell<Vec<i32>>| v.borrow().len();
        let ps_a = n(&self.active_particles) + n(&self.active_model_based) + n(&self.active_geometry_sourced);
        let ps_f = n(&self.free_particles) + n(&self.free_model_based) + n(&self.free_geometry_sourced);
        format!(
            "Active effects: N/{} A/{} F/{} T/{}, decals: N/{} A/{} F/{}, particle systems: N/{} A/{} F/{}, total particles: {}, density: {:.6}\n",
            self.running_effect_count(),
            n(&self.active_visual).trunc::<i32>(),
            n(&self.free_visual_slots).trunc::<i32>(),
            self.visual_effects.borrow().len().trunc::<i32>(),
            self.started_decal_count(),
            n(&self.active_decals).trunc::<i32>(),
            n(&self.free_decals).trunc::<i32>(),
            self.drawn_particle_systems(),
            ps_a.trunc::<i32>(),
            ps_f.trunc::<i32>(),
            self.particle_count.get(),
            f64::from(f32::from_bits(self.density_bits())),
        )
    }

    /// Copies the description's colors and alphas into the flash lists and stores its duration. The rate is `1 / duration` and the timer is reset to 0.
    /// With a position the flash is positional (position and radius stored); otherwise it is not positional.
    pub fn start_screen_flash(&self, desc: &LightDescription, pos: Option<&Vector2>, radius: f32) {
        *self.flash_colors.borrow_mut() = desc.vectors.clone();
        *self.flash_alphas.borrow_mut() = desc.floats.clone();
        self.set_flash_duration(desc.float_30);
        self.set_flash_rate(1.0f32 / desc.float_30);
        self.set_flash_t(0.0);
        match pos {
            None => self.set_flash_positional(0),
            Some(p) => {
                self.set_flash_positional(1);
                self.set_flash_pos([p.x, p.y]);
                self.set_flash_radius(radius);
            }
        }
    }

    /// Copies the description's colors and alphas into the tint lists and stores its duration. The rate is `1 / duration` and the timer is reset to 0.
    pub fn start_lighting_tint(&self, desc: &LightDescription) {
        *self.tint_colors.borrow_mut() = desc.vectors.clone();
        *self.tint_alphas.borrow_mut() = desc.floats.clone();
        self.set_f1040(desc.float_30);
        self.set_f104c(1.0f32 / desc.float_30);
        self.set_f1048(0.0);
    }

    /// The xz position handed to positional ancillaries: the source translation passed through the effect transform. x = ((r0.x*s.x + r0.y*s.y) + r0.z*s.z) * scale + t.x, and z is the same using row 2 and t.z.
    pub fn ancillary_position(effect: &VisualEffect) -> Vector2 {
        let e = effect.effect.borrow();
        let s = effect.source.borrow().trans_scale;
        let r = &e.rot.rows;
        let scale = e.trans_scale[3];
        let x = r[0].x * s[0] + r[0].y * s[1] + r[0].z * s[2];
        let z = s[0] * r[2].x + s[1] * r[2].y + s[2] * r[2].z;
        Vector2 { x: x * scale + e.trans_scale[0], y: z * scale + e.trans_scale[2] }
    }

    /// Clears the shake handle, then starts each event of the effect's description by its flags. Flag 1 starts a screen shake (positional with flag 2) and stores its handle. Otherwise flag 4 starts a screen flash (positional with flag 2, radius from the event). Otherwise flag 8 starts a lighting tint.
    pub fn start_ancilliary(&self, effect: &VisualEffect) {
        let pos = Self::ancillary_position(effect);
        effect.st.borrow_mut().screen_shake_id = 0;
        let events = {
            let st = self.collection.s.borrow();
            st.effects[effect.st.borrow().manager_slot.wrap::<usize>()].events.clone()
        };
        for ev in &events {
            let flags = ev.id;
            let i = ev.sfx_id as usize;
            if flags & 1 != 0 {
                let shake = self.collection.s.borrow().shakes[i].clone();
                let p = if flags & 2 != 0 { Some(&pos) } else { None };
                let h = sl_renderer().start_screen_shake_description(&shake, p);
                effect.st.borrow_mut().screen_shake_id = h.cast_signed();
            } else if flags & 4 != 0 {
                let light = self.collection.s.borrow().lights[i].clone();
                if flags & 2 != 0 {
                    self.start_screen_flash(&light, Some(&pos), ev.float_20);
                } else {
                    self.start_screen_flash(&light, None, 0.0);
                }
            } else if flags & 8 != 0 {
                let light = self.collection.s.borrow().lights[i].clone();
                self.start_lighting_tint(&light);
            }
        }
    }

    /// Stops and clears a running shake. If the description's stop effect name is not empty, that effect is created, given the source and effect transforms, started with transition 0, and released.
    pub fn stop_ancilliary(&self, effect: &VisualEffect) {
        if effect.st.borrow().screen_shake_id != 0 {
            sl_renderer().stop_screen_shake(effect.st.borrow().screen_shake_id.cast_unsigned());
            effect.st.borrow_mut().screen_shake_id = 0;
        }
        let name = {
            let st = self.collection.s.borrow();
            st.effects[effect.st.borrow().manager_slot.wrap::<usize>()].name.clone()
        };
        if name.is_empty() {
            return;
        }
        let mut out: Option<Rc<dyn VisualEffectInterface>> = None;
        if self.create_visual_effect_by_name(&name, &mut out) {
            let e = out.as_ref().expect("CreateVisualEffect true without an effect");
            e.set_source_transform(&effect.source.borrow());
            e.set_effect_transform(&effect.effect.borrow());
            e.start(VisualEffectTransitionType(0));
        }
        if let Some(e) = out {
            // Kept as a real reference count because the pools read it.
            framework::refcount::release(&*e);
        }
    }

    /// When the range has more than one step, `k = (current scale counter - lo) / (hi - lo - 1)` (integer division) blends each of two min/max pairs between their low and high values. Otherwise the low values are used.
    /// Both pairs are set as two float params on the component, and the result is returned.
    pub fn update_lod_scale(&self, rec: &DescriptionRec, comp: &ComponentRec) -> bool {
        let lo = i32::from(rec.byte_60);
        let hi = i32::from(rec.byte_61);
        let (a, b) = if hi - 1 > lo {
            let k = (self.lod_current().cast_signed()).wrapping_sub(lo) / (hi - lo - 1);
            let k = k.to_f32_lossy();
            let f = &rec.floats_68;
            ((f[1] - f[0]) * k + f[0], (f[3] - f[2]) * k + f[2])
        } else {
            (rec.floats_68[0], rec.floats_68[2])
        };
        let c = comp.component.as_ref().expect("cComponentRec without a component (the original crashes)");
        c.set_float_params(VisualEffectParamType(0x102), &[a, b])
    }

    /// Reuses a free index if one is available, moving it to the in-use list. Otherwise creates a new dynamic particle effect, initializes it, sets its global params, and pushes its index and the effect into the pool through a counted handle (count ends at 1).
    pub fn new_dynamic_particle_effect(&self) -> Rc<DynamicParticleEffect> {
        let free = self.free_dynamic.borrow_mut().pop();
        if let Some(i) = free {
            self.active_dynamic.borrow_mut().push(i);
            return self.dynamic_particle_effects.borrow()[i.wrap::<usize>()]
                .clone()
                .expect("null pool slot (the original crashes)");
        }
        let e = Rc::new(DynamicParticleEffect::new());
        e.init();
        e.set_global_params(Some(Rc::new(self.global_params_snapshot())));
        let idx = self.dynamic_particle_effects.borrow().len().trunc::<i32>();
        self.active_dynamic.borrow_mut().push(idx);
        e.add_ref();
        e.add_ref();
        self.dynamic_particle_effects.borrow_mut().push(Some(e.clone()));
        e.release();
        e
    }

    /// Reuses a free slot: moves it to the in-use list and returns its pool entry. Otherwise creates a new visual effect that refers to this manager (adding a reference and releasing any old one), and pushes its index and the effect into the pool through a counted handle (count ends at 1).
    pub fn new_visual_effect(&self) -> Rc<VisualEffect> {
        let free = self.free_visual_slots.borrow().last().copied();
        if let Some(i) = free {
            self.free_visual.borrow_mut().push(i);
            self.free_visual_slots.borrow_mut().pop();
            let idx = *self.free_visual.borrow().last().unwrap();
            return self.visual_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null pool slot (the original crashes)");
        }
        let e = VisualEffect::new();
        let me = self.me.upgrade().expect("cSC4EffectsManager outside its Rc");
        let same = e.manager.borrow().as_ref().is_some_and(|m| Rc::ptr_eq(m, &me));
        if !same {
            drop(e.manager.borrow_mut().replace(me));
        }
        let idx = self.visual_effects.borrow().len().trunc::<i32>();
        self.free_visual.borrow_mut().push(idx);
        e.add_ref();
        e.add_ref();
        self.visual_effects.borrow_mut().push(Some(e.clone()));
        e.release();
        e
    }

    /// Reuses a free index: moves it to the in-use list and returns its pool entry. Otherwise creates a new particles effect, initializes it and sets its global params. When render property 25 is set and a vertex buffer extension is present, the extension is set on the effect. The index and effect are then stored in the pool through a counted handle.
    pub fn new_particles_effect(&self) -> Rc<ParticlesEffect> {
        let free = self.free_particles.borrow_mut().pop();
        if let Some(i) = free {
            self.active_particles.borrow_mut().push(i);
            return self.particles_effects.borrow()[i.wrap::<usize>()]
                .clone()
                .expect("null pool slot (the original crashes)");
        }
        let e = Rc::new(ParticlesEffect::new());
        ParticlesEffectVirtuals::init(&*e);
        particles_set_global_params(&e, self);
        let vb =
            ctx().try_render_properties().expect("SL::spRenderProperties null (the original crashes)").bool_value(25);
        if vb && let Some(ext) = self.f10e8.borrow().clone() {
            particles_set_vertex_buffer_extension(&e, &ext);
        }
        let idx = self.particles_effects.borrow().len().trunc::<i32>();
        self.active_particles.borrow_mut().push(idx);
        ComponentEffect::add_ref(&*e);
        ComponentEffect::add_ref(&*e);
        self.particles_effects.borrow_mut().push(Some(e.clone()));
        ComponentEffect::release(&*e);
        e
    }

    /// Reuses a free index: moves it to the in-use list and returns its pool entry. Otherwise creates a new decal effect, initializes it, and stores its index and the effect in the pool through a counted handle.
    pub fn new_decal_effect(&self) -> Rc<DecalEffect> {
        let free = self.free_decals.borrow_mut().pop();
        if let Some(i) = free {
            self.active_decals.borrow_mut().push(i);
            return self.decal_effects.borrow()[i.wrap::<usize>()]
                .clone()
                .expect("null pool slot (the original crashes)");
        }
        let e = Rc::new(DecalEffect::new());
        e.init();
        let idx = self.decal_effects.borrow().len().trunc::<i32>();
        self.active_decals.borrow_mut().push(idx);
        ComponentEffect::add_ref(&*e);
        ComponentEffect::add_ref(&*e);
        self.decal_effects.borrow_mut().push(Some(e.clone()));
        ComponentEffect::release(&*e);
        e
    }

    /// Parses the effects files using the 3D view; see [`Self::parse_effects_files_with`].
    pub fn parse_effects_files(&self) {
        self.parse_effects_files_with(sl_view3d().as_ref());
    }

    /// Parses the effect files with the view given. The file parser (`feb0`) runs `parse_files`:
    /// if it fails, the view's error report string is set to the parser's error string; else the
    /// view's error string is cleared (null in the original, "" here) and, with the message system,
    /// a standard message of type 0xc9f775bb is posted, with false as the second argument.
    pub fn parse_effects_files_with(&self, view: Option<&Rc<dyn View3DWinInterface>>) {
        let fp = self.file_parser.borrow().clone().expect("+0xeb0 null (the original crashes)");
        if !fp.parse_files() {
            let err = fp.error_string();
            if let Some(v) = view {
                v.set_error_report_string(&err);
            }
            return;
        }
        if let Some(v) = view {
            v.set_error_report_string("");
        }
        let Some(ms2) = sl_ms2() else { return };
        ms2.post(&msg::EffectsParsed::default(), false);
    }

    /// Handles a message with the game's services; see [`Self::do_message_with`].
    fn do_message_impl(&self, msg: &MessageRef) -> bool {
        self.do_message_typed(msg)
    }

    /// Returns true if not initialized. Otherwise clears the initialized flag and tears down, in order:
    /// 1. Unregisters from the game data registry. The extra reference from the interface query is balanced by the release, so the count is unchanged.
    /// 2. Shuts down, clears and releases the two held objects.
    /// 3. Removes the tickable object and stops the tick timer.
    /// 4. Unsubscribes from the CCM notifications, plus the two debug notifications when debug functionality is enabled.
    /// 5. Removes the 11 notification subscriptions in [`SUBSCRIPTIONS`] and each message trigger's notification.
    /// 6. Clears the binding and trigger maps. Shuts down, clears and releases the effect maps, and empties the name lists. Releases the saved-resource object, then shuts down, clears and releases the file parser (no null check).
    /// 7. Shuts down every effect in each pool front to back, then releases them back to front and empties the pools. The free and in-use index lists are left as they are.
    /// 8. Destroys the collection's component descriptions, effects and their index, particle descriptions (released back to front) and index, dynamic descriptions and index, decal descriptions and index, and shake descriptions and index. Lights, bindings and triggers remain.
    /// 9. Clears and releases the vertex buffer extension. If the render-view registration succeeded, removes the view object and clears and releases the remaining held objects. Clears the flag.
    pub fn shutdown_impl(&self) -> bool {
        if self.initialized.get() == 0 {
            return true;
        }
        self.initialized.set(0);
        // SysServPtr<GameDataRegistryInterface, 0xe898ed03, 0xebe0e860> over GetFramework()
        if let Some(reg) = ctx().try_game_data_registry() {
            let me = self.me.upgrade().map(|m| m as Rc<dyn Object>);
            reg.remove_child_entry(me.as_ref());
        }
        for c in [&self.f1050, &self.f1058] {
            let o = c.borrow().clone();
            if let Some(o) = o {
                // Stops the visual effect with transition type 1.
                o.stop(VisualEffectTransitionType(1));
                let o = c.borrow_mut().take();
                if let Some(o) = o {
                    // Kept as a real count (observable): a visual effect's count is read by the pools.
                    framework::refcount::release(&*o);
                }
            }
        }
        if let Some(atm) = crate::dynamic_particle_effect::sl_atm() {
            atm.remove_tickable_object(Some(&self.as_target()), 0xc0);
        }
        // Stops the tick timer if it exists.
        if let Some(t) = self.tick_timer.borrow().as_ref() {
            t.stop();
        }
        // Removes this manager's notification from the cheat code manager,
        // then unregisters the effect cheat code.
        if let Some(ccm) = ctx().try_ccm() {
            ccm.remove_notification2(&self.as_target(), 0);
            ccm.unregister_cheat_code(CheatCode::Effect as u32);
            if self.debug_functionality_enabled() {
                ccm.unregister_cheat_code(CheatCode::Snow as u32);
                ccm.unregister_cheat_code(CheatCode::HeapCheck as u32);
            }
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.as_target();
            SUBSCRIPTIONS.remove(&*ms2, &t);
            let mut i = 0;
            loop {
                let ty = {
                    let st = self.collection.s.borrow();
                    match st.triggers.get(i) {
                        Some(tr) => tr.trigger_id,
                        None => break,
                    }
                };
                ms2.remove_notification(&t, ty);
                i += 1;
            }
        }
        self.effect_key_map.borrow_mut().clear();
        self.trigger_map.borrow_mut().clear();
        let maps = self.effect_maps.borrow().clone();
        if let Some(m) = maps {
            m.shutdown();
            drop(self.effect_maps.borrow_mut().take());
        }
        self.sorted_particles.borrow_mut().clear();
        self.f1088.borrow_mut().clear();
        drop(self.effects_parser.borrow_mut().take());
        let fp = self.file_parser.borrow().clone().expect("+0xeb0 null (the original crashes)");
        fp.shutdown();
        drop(self.file_parser.borrow_mut().take());

        shutdown_pool(
            &self.visual_effects,
            |e| e.shutdown(),
            |e| {
                e.release();
            },
        );
        shutdown_pool(
            &self.decal_effects,
            |e| e.shutdown(),
            |e| {
                ComponentEffect::release(&**e);
            },
        );
        shutdown_pool(
            &self.particles_effects,
            |e| ParticlesEffectVirtuals::shutdown(&**e),
            |e| {
                ComponentEffect::release(&**e);
            },
        );
        shutdown_pool(&self.model_based_effects, model_based_shutdown, model_based_release);
        // Shuts the pool down, releasing the geometry-sourced particles effect it holds.
        shutdown_pool(
            &self.geometry_sourced_effects,
            |e| ParticlesEffectVirtuals::shutdown(&**e),
            |e| {
                ComponentEffect::release(&**e);
            },
        );
        shutdown_pool(
            &self.dynamic_particle_effects,
            |e| {
                e.shutdown();
            },
            |e| {
                ComponentEffect::release(&**e);
            },
        );

        {
            let mut st = self.collection.s.borrow_mut();
            st.components.clear();
            st.effects.clear();
            st.effect_index.clear();
        }
        let parts = std::mem::take(&mut self.collection.s.borrow_mut().particles);
        for p in parts.iter().rev() {
            p.release();
        }
        drop(parts);
        {
            let mut st = self.collection.s.borrow_mut();
            st.particle_index.clear();
            st.dynamics.clear();
            st.dynamic_index.clear();
            st.decals.clear();
            st.decal_index.clear();
            st.shakes.clear();
            st.shake_index.clear();
        }

        let p = self.f10e8.borrow_mut().take();
        if let Some(p) = p {
            // the driver's Release (graphic classes keep their own counts)
            framework::refcount::release(&*p); // Releases the pooled effect's reference.
        }
        let r = self.renderer.borrow().clone();
        if let Some(r) = r {
            // Removes this manager's view object from the renderer (`renderer`).
            let me: Rc<dyn ViewObject3DInterface> = self.me.upgrade().expect("cSC4EffectsManager outside its Rc");
            r.remove_view_object(Some(&me));
            let r = self.renderer.borrow_mut().take();
            if let Some(r) = r {
                // Render3D is a counted class (its last Release runs Shutdown)
                framework::refcount::release(&*r); // Releases the reference held on the effect.
            }
        }
        let p = self.weather_sim.borrow_mut().take();
        if let Some(p) = p {
            // WeatherSimulator is a counted class (its last Release runs Shutdown)
            framework::refcount::release(&*p); // Releases the pooled effect's reference.
        }
        self.set_update_enabled(0);
        true
    }
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttsd2si;

/// The cheat command's local transform: both flag bytes are zero, the rotation starts from the zero constant and is then set to identity, the translation is zero and the scale is 1.0.
fn cheat_identity_transform() -> Transform {
    let mut t = Transform::default();
    let k = ::av_scene3d::utilities::SCENE_K_ZERO;
    t.rot.rows.fill(Vector3 { x: k, y: k, z: k });
    t.rot.rows[0].x = 1.0;
    t.rot.rows[1].y = 1.0;
    t.rot.rows[2].z = 1.0;
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t.generation = 0;
    t.flags = 0;
    t
}

/// The 'prop' cheat command creates the prop occupant visual effect through the class-object lookup (slot 3).
pub const CLSID_PROP_OCCUPANT_VISUAL_EFFECT: u32 = 0x2977_aa49;

// ===================================================================== R-O2-01a

/// What `NewParticlesEffect`, `NewModelBasedParticlesEffect` and `NewGeometrySourcedParticlesEffect`
/// hand to `CreateComponentFromDescription` (the original keeps all three as ParticlesEffect*).
pub enum PooledParticles {
    Plain(Rc<ParticlesEffect>),
    /// The model-based particles effect pool.
    ModelBased(Rc<ModelBasedParticlesEffectObj>),
    /// The geometry-sourced particles effect pool.
    Geometry(Rc<GeometrySourcedParticlesEffect>),
}

/// The effect as a component effect, the form the component record keeps.
fn pooled_component(p: &PooledParticles) -> Rc<dyn ComponentEffect> {
    match p {
        PooledParticles::Plain(e) => e.clone() as Rc<dyn ComponentEffect>,
        PooledParticles::ModelBased(m) => Rc::new(ModelBasedComponent(m.clone())) as Rc<dyn ComponentEffect>,
        PooledParticles::Geometry(g) => g.clone() as Rc<dyn ComponentEffect>,
    }
}

/// This handle presents the model-based particles effect as a component effect. Its `Stop` and `SetVoidParams` are its own overrides; the other seven slots come from the base particles effect.
///
/// The effect is generic over its base, so the record holds this handle around the same `Rc`. `AddRef` and Release act on the effect's own count, so the pool sees the same references. No slot holds a borrow while it runs: the base calls the overrides back through `this`.
pub struct ModelBasedComponent(pub Rc<ModelBasedParticlesEffectObj>);

impl ComponentEffect for ModelBasedComponent {
    /// Slot 0: start, inherited from the base particles effect.
    fn start(&self, transition: VisualEffectTransitionType) {
        self.0.base.effect.start_impl(&*self.0, transition);
    }
    /// Slot 1: stop. Runs the model-based stop first, then the base stop.
    fn stop(&self, transition: VisualEffectTransitionType) {
        self.0.stop(transition);
    }
    /// Slot 2: reports whether the effect is started, inherited from the base.
    fn is_started(&self) -> bool {
        self.0.base.effect.is_started_impl()
    }
    /// Slot 3: sets the transforms, inherited from the base.
    fn set_transforms(&self, source_transform: &Transform, effect_transform: &Transform) {
        self.0.base.effect.set_transforms_impl(source_transform, effect_transform);
    }
    /// Slot 4: a no-op, inherited from the base.
    fn apply_effect(&self, seconds: f32) {
        self.0.base.effect.apply_effect_impl(seconds);
    }
    /// Slot 5: sets float parameters, inherited from the base.
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        self.0.base.effect.set_float_params_impl(&*self.0, param_type, values)
    }
    /// Slot 6: sets void parameters, the model-based override.
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut std::ffi::c_void]) -> bool {
        self.0.set_void_params(param_type, values)
    }
    /// Slot 7: adds a reference, inherited from the base.
    fn add_ref(&self) -> u32 {
        self.0.base.base_add_ref()
    }
    /// Slot 8: releases a reference, inherited from the base.
    fn release(&self) -> u32 {
        self.0.base.base_release(&self.0)
    }
}

/// Slot 12 sets the description on the pooled effect, which may be a particles, model-based or geometry-sourced effect. The collection keeps the descriptions as `Rc<FxParticlesDescription>` (`effects_collection.rs`), as the effects take them.
fn pooled_set_description(p: &PooledParticles, d: &Rc<FxParticlesDescription>) {
    match p {
        PooledParticles::Plain(e) => e.set_description_impl(&**e, d),
        PooledParticles::ModelBased(m) => m.set_description(d),
        PooledParticles::Geometry(g) => g.set_description_impl(d),
    }
}

/// Links `prev` to `next` as its chain successor, then suppresses emission on `next`.
fn model_based_chain(prev: &ModelBasedParticlesEffectObj, next: &Rc<ModelBasedParticlesEffectObj>) {
    prev.set_chain_system(Some(next.clone()));
    next.base.effect.suppress_emission();
}

/// Creates a model-based particles effect, then runs Init (slot 9) and `SetGlobalParams` (slot 15) on it.
fn make_model_based_particles_effect(mgr: &EffectsManager) -> Rc<ModelBasedParticlesEffectObj> {
    let m = ModelBasedParticlesEffect::new_rc();
    m.init();
    model_based_set_global_params(&m, mgr);
    m
}

/// `SetGlobalParams` (slot 15) on a new model-based effect has the same gap as [`particles_set_global_params`]: it does not keep a live pointer to the manager.
fn model_based_set_global_params(e: &ModelBasedParticlesEffectObj, mgr: &EffectsManager) {
    e.base.effect.set_global_params(Some(Rc::new(mgr.global_params_snapshot())));
}

/// `SetGlobalParams` (slot 15) on a new geometry-sourced effect has the same gap as [`particles_set_global_params`]: it does not keep a live pointer to the manager.
fn geometry_set_global_params(e: &GeometrySourcedParticlesEffect, mgr: &EffectsManager) {
    e.base.set_global_params(Some(Rc::new(mgr.global_params_snapshot())));
}

/// Replaces the component held in the record. If the new pointer equals the stored one, nothing happens. Otherwise the new component gets `AddRef` (if non-null), is stored, and the old one gets Release (if non-null).
fn assign_component(rec: &mut ComponentRec, c: Option<Rc<dyn ComponentEffect>>) {
    let same = match (&rec.component, &c) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    if let Some(n) = &c {
        n.add_ref();
    }
    let old = std::mem::replace(&mut rec.component, c);
    if let Some(o) = old {
        o.release();
    }
}

/// Picks the best level-of-detail effect among `indices`. An effect qualifies when its LOD value is at most `lod` (unsigned) and greater than the best so far (signed, starting at 0). The first of equal candidates wins; -1 is returned if none qualifies.
fn best_lod_effect(
    indices: impl Iterator<Item = i32>,
    effects: &[crate::misc_effect_definitions::FxEffectDescription],
    lod: u32,
) -> i32 {
    let mut best_lod = 0i32;
    let mut best = -1i32;
    for i in indices {
        let f8 = effects[i.wrap::<usize>()].value;
        if f8 <= lod && (f8.cast_signed()) > best_lod {
            best_lod = f8.cast_signed();
            best = i;
        }
    }
    best
}

/// The effect key of a visual effect, as stored when it is created; no field in
/// `visual_effect.rs` yet.
fn visual_effect_key(e: &VisualEffect) -> EffectKey {
    let m = e.manager.borrow().clone().expect("cSC4VisualEffect without its manager (+0x190)");
    m.visual_keys.borrow().get(&(std::ptr::from_ref::<VisualEffect>(e) as usize)).copied().unwrap_or_default()
}

/// Stores the effect key for this visual effect. Layout difference only: `visual_effect.rs` has no field for it yet, so the manager keeps it by effect address in `visual_keys` (the pool keeps every effect alive while the manager lives). The constructor's {0, 0} is the default.
fn set_visual_effect_key(m: &EffectsManager, e: &VisualEffect, key: EffectKey) {
    m.visual_keys.borrow_mut().insert(std::ptr::from_ref::<VisualEffect>(e) as usize, key);
}

/// Calls the SL services through `ctx()`, one helper per external call made by Init, load-all-effects, render-properties-changed and effects-tick handling.
impl EffectsManager {
    /// Returns the id of the current thread, via the framework's thread wrapper.
    fn current_thread_id(&self) -> u32 {
        framework::threading::Thread::current_thread_id().trunc::<u32>()
    }
    /// Sends a progress message of the given kind with an empty string, through the SL message service.
    fn send_progress_message(&self, kind: u32) {
        let ms2 = sl_ms2();
        let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
        ::av_lib::utility::send_progress_message(kind, &EngineString::new(), &svc);
    }
    /// `SL::spTerrainMap` slots 6 `CellWidth`, 7 `CellCountX`, 8 `CellCountZ` (no null check).
    fn terrain_metrics(&self) -> (f32, i32, i32) {
        let tm = ctx().try_terrain_map().expect("SL::spTerrainMap null (the original crashes)");
        (tm.cell_width(), tm.cell_count_x(), tm.cell_count_z())
    }
    /// Stores the renderer in `renderer`, then adds this manager to it as a view object with
    /// arguments 5 and 1900.
    fn renderer_add_view_object(&self) -> Rc<dyn Render3DInterface> {
        let r = sl_renderer();
        let me: Rc<dyn ViewObject3DInterface> = self.me.upgrade().expect("cSC4EffectsManager outside its Rc");
        r.add_view_object(Some(&me), 5, 1900);
        r
    }
    /// Obtains the vertex buffer extension: asks the renderer for its draw context, takes that context's driver, and queries the driver for the extension interface. The driver answers with itself, since the extension is one of its faces.
    fn vertex_buffer_extension(&self) -> Option<Rc<dyn Object>> {
        let dc = sl_renderer().get_draw_context()?;
        let d = dc.driver.borrow().clone()?;
        // The extension is a role of the driver: it is only handed out when the driver answers it.
        framework::object::role::<dyn crate::particles_effect::ParticlesVertexBufferExtension, _>(&d)?;
        Some(d as Rc<dyn Object>)
    }
    /// Creates the file parser from the class factory registered by the resource library.
    fn create_file_parser(&self) -> Rc<FileParser> {
        FileParser::new()
    }
    /// Creates the effects parser from the class factory registered by the game director (com/classes.rs).
    fn create_effects_parser(&self) -> Rc<crate::effects_parser::EffectsParser> {
        crate::effects_parser::EffectsParser::new()
    }
    fn ms2_add_notifications(&self, list: Subscriptions) {
        let Some(ms2) = sl_ms2() else { return };
        list.add(&*ms2, &self.as_target());
    }
    /// Adds this manager's notification to the cheat code manager, with argument 0.
    fn ccm_add_notification(&self) -> bool {
        let Some(ccm) = ctx().try_ccm() else { return false };
        ccm.add_notification2(&self.as_target(), 0);
        true
    }
    /// `SL::spCCM` slot 3 RegisterCheatCode(id, EngineString(name)) ([`CheatCode::name`]).
    fn ccm_register_cheat(&self, code: CheatCode) {
        let ccm = ctx().try_ccm().expect("SL::spCCM null (Init tests it first)");
        ccm.register_cheat_code(code as u32, code.name());
    }
    /// Sets the effects tick callback on the callback timer, creating the timer if it is absent. Then adds this object as a tickable object with the ATM service, using 0xc0.
    fn start_tick(&self) {
        {
            let mut t = self.tick_timer.borrow_mut();
            let timer = t.get_or_insert_with(::av_win::rz::CallbackTimer::new);
            timer.set_callback_function(Some(Box::new(|| effects_tick_callback(std::ptr::null_mut()))));
        }
        if let Some(atm) = crate::dynamic_particle_effect::sl_atm() {
            atm.add_tickable_object(Some(&self.as_target()), 0xc0);
        }
    }
    /// Each step uses its own game data registry pointer: adds an "effects" node for this manager, then adds a "`create_effect`" value bound to the create-effect callback.
    fn register_game_data(&self) {
        use crate::ns_game_data_registry as gdr;
        let me: Option<Rc<dyn Object>> = self.me.upgrade().map(|x| x as Rc<dyn Object>);
        let reg = ctx().try_game_data_registry();
        gdr::add_node_c_effects_manager(me.as_ref(), "effects", None, 0, std::ptr::null_mut(), reg.as_ref());
        drop(reg);
        let reg = ctx().try_game_data_registry();
        let ctx = std::ptr::from_ref::<EffectsManager>(self) as *mut std::ffi::c_void;
        gdr::add_value_c_effects_manager(
            std::ptr::null_mut(),
            "create_effect",
            EffectsManager::s_create_effect,
            me.as_ref(),
            0,
            ctx,
            reg.as_ref(),
        );
    }
    /// Checks the framework command line for the 'effects' switch and returns its value, if present.
    fn command_line_effects(&self) -> Option<String> {
        let args = ctx().try_fw().map_or_default(|f| f.command_line());
        let cmd = CmdLine::new(args);
        let mut value = String::new();
        cmd.is_switch_present_value("effects", &mut value, true).then_some(value)
    }
    /// Returns the plugin directory path with 'main.fx' appended. The result is empty when the game service is absent.
    fn plugin_main_fx(&self) -> String {
        let mut s = EngineString::new();
        if let Some(app) = ctx().try_sc4() {
            app.get_plugin_directory(&mut s);
        }
        format!("{}main.fx", s.as_str())
    }
    /// Returns the data directory path with 'Effects/config.fx' appended. The result is empty when the game service is absent.
    fn data_config_fx(&self) -> String {
        let mut s = EngineString::new();
        if let Some(app) = ctx().try_sc4() {
            app.get_data_directory(&mut s, -1);
        }
        format!("{}Effects/config.fx", s.as_str())
    }
    /// Checks whether the file exists.
    fn file_exists(&self, p: &str) -> bool {
        framework::file::DiskFile::exists(p)
    }
    fn has_rm(&self) -> bool {
        ctx().try_rm().is_some()
    }
    /// Looks up the effects resource for the key in the resource manager. If found, adds it to this manager's collection. That collection is the manager's own member, so the add goes straight into it.
    fn load_resource_effects(&self, k: (u32, u32, u32)) -> bool {
        let Some(rm) = ctx().try_rm() else { return false };
        let key = PersistResourceKey { type_id: k.0, group_id: k.1, instance_id: k.2 };
        let Some(r) = av_api::sl::rm_get::<dyn EffectsResourceInterface>(&*rm, &key) else { return false };
        let res = crate::effects_resource::EffectsResource::concrete(&r)
            .expect("cISC4EffectsResource is a cSC4EffectsResource");
        res.collection.add_to_collection(&self.collection);
        true
    }
    /// Asks the resource manager for the available resource list for type 0xea5118b0, then reads
    /// the list's size and then each key in order; a failed call is an empty list.
    fn resource_effect_keys(&self) -> Vec<(u32, u32, u32)> {
        let Some(rm) = ctx().try_rm() else { return Vec::new() };
        let Some(list) = rm.get_available_resource_list_for_type(0xea51_18b0) else { return Vec::new() };
        (0..list.size()).map(|i| list.get_key(i)).map(|k| (k.type_id, k.group_id, k.instance_id)).collect()
    }
    /// When loading all effects, points the effects parser at this manager, then gives that parser to the file parser as its command parser.
    fn file_parser_set_parser(&self) {
        let p = self.effects_parser.borrow().clone().expect("+0xeb8 null (the original crashes)");
        let ep: Rc<dyn av_iface::EffectsParserInterface> = p.clone();
        let me = self.me.upgrade().map(|r| r as Rc<dyn EffectsManagerInterface>);
        ep.set_manager(me.as_ref());
        let cp: Rc<dyn ::av_res::res_command_parser::CommandParserInterface> = p;
        let fp = self.file_parser.borrow().clone().expect("+0xeb0 null (the original crashes)");
        fp.set_parser(Some(&cp));
    }
    /// Adds the given path to the file parser's input list, with a mode value.
    fn file_parser_add_file(&self, p: &str, mode: u32) {
        let fp = self.file_parser.borrow().clone().expect("+0xeb0 null (the original crashes)");
        fp.add_input_file_path(p, mode.trunc::<u16>());
    }
    /// Asks the effects parser to start its test effects.
    fn effects_parser_start_test_effects(&self) {
        let ep: Rc<dyn av_iface::EffectsParserInterface> =
            self.effects_parser.borrow().clone().expect("+0xeb8 null (the original crashes)");
        ep.start_test_effects();
    }
    /// Whether the file parser reports that its files have been modified.
    fn file_parser_changed(&self) -> bool {
        self.file_parser.borrow().as_ref().expect("+0xeb0 null (the original crashes)").parse_files_modified()
    }
    /// Gets the ambient wind from `weather_sim` into two floats. Unlike the original game,
    /// `weather_sim` is
    /// kept as a generic object; its weather simulator interface is `SL::spWeatherSim`, the object
    /// Init stored.
    fn ambient_wind(weather: &dyn WeatherSimulatorInterface) -> [f32; 2] {
        let mut out = [0.0f32; 2];
        weather.get_ambient_wind(Some(&mut out));
        out
    }
    /// Current month and day of month, from the date utility.
    fn today(&self) -> (u32, u32) {
        let d = framework::date::JulianDate::today();
        (d.month(), d.day_of_month())
    }
    fn render_float(&self, id: u32) -> f32 {
        ctx().try_render_properties().expect("SL::spRenderProperties null (the original crashes)").float_value(id)
    }
    fn render_int(&self, id: u32) -> i32 {
        ctx().try_render_properties().expect("SL::spRenderProperties null (the original crashes)").int_value(id)
    }
    fn render_bool(&self, id: u32) -> bool {
        ctx().try_render_properties().expect("SL::spRenderProperties null (the original crashes)").bool_value(id)
    }
    /// Viewport-to-world conversion factor. Converting 1.0 viewport unit yields this exact value.
    fn view_utilities_f158(&self) -> f32 {
        ctx().view_utilities().viewport_units_to_world_units(1.0)
    }
    /// Enables or disables rendering to the screen on the GS2 graphics service.
    fn gs2_set_enable_render_to_screen(&self, on: bool) {
        ctx().try_gs2().expect("SL::spGS2 null (the original crashes)").set_enable_render_to_screen(on);
    }
    /// Configures the texture binding factory: sets the free pool maximum (the value is truncated to an integer and its low 32 bits are passed), the LOD offset, and the internal texture bit depth.
    /// No null check is made, so the factory must exist.
    fn texture_binding_factory(&self, a: f64, b: i32, c: i32) {
        let f = ctx()
            .try_texture_binding_factory_service()
            .expect("cIS3DTextureBindingFactory service null (the original crashes)");
        let v = if a.is_nan() || a >= 9.223_372_036_854_776e18 || a < -9.223_372_036_854_776e18 {
            i64::MIN
        } else {
            a.trunc_sat::<i64>()
        };
        f.set_free_pool_max(v.trunc::<u32>());
        f.set_lod_offset(b.cast_unsigned());
        f.set_internal_texture_bit_depth(c.cast_unsigned());
    }
    fn has_simulator(&self) -> bool {
        ctx().try_simulator().is_some()
    }
    /// Forces a full redraw of the renderer. No null check is made.
    fn renderer_force_full_redraw(&self) {
        self.renderer.borrow().clone().expect("+0x10d8 null (the original crashes)").force_full_redraw();
    }
}

impl EffectsManager {
    /// Returns a model-based particles effect. If a pooled index is free, it is taken from the back of the free list, marked in use, and its pooled effect is returned.
    /// Otherwise a new effect is created, initialised, given the global params, its index is marked in use, and it is added to the pool through a scoped reference count.
    pub fn new_model_based_particles_effect(&self) -> Rc<ModelBasedParticlesEffectObj> {
        let free = self.free_model_based.borrow_mut().pop();
        if let Some(i) = free {
            self.active_model_based.borrow_mut().push(i);
            return self.model_based_effects.borrow()[i.wrap::<usize>()]
                .clone()
                .expect("null pool slot (the original crashes)");
        }
        let e = make_model_based_particles_effect(self);
        let idx = self.model_based_effects.borrow().len().trunc::<i32>();
        self.active_model_based.borrow_mut().push(idx);
        model_based_add_ref(&e);
        model_based_add_ref(&e);
        self.model_based_effects.borrow_mut().push(Some(e.clone()));
        model_based_release(&e);
        e
    }

    /// Same as the model-based variant, using the geometry-sourced free list, in-use list and pool.
    pub fn new_geometry_sourced_particles_effect(&self) -> Rc<GeometrySourcedParticlesEffect> {
        let free = self.free_geometry_sourced.borrow_mut().pop();
        if let Some(i) = free {
            self.active_geometry_sourced.borrow_mut().push(i);
            return self.geometry_sourced_effects.borrow()[i.wrap::<usize>()]
                .clone()
                .expect("null pool slot (the original crashes)");
        }
        let g = GeometrySourcedParticlesEffect::new();
        ParticlesEffectVirtuals::init(&*g);
        geometry_set_global_params(&g, self);
        let idx = self.geometry_sourced_effects.borrow().len().trunc::<i32>();
        self.active_geometry_sourced.borrow_mut().push(idx);
        ComponentEffect::add_ref(&*g);
        ComponentEffect::add_ref(&*g);
        self.geometry_sourced_effects.borrow_mut().push(Some(g.clone()));
        ComponentEffect::release(&*g);
        g
    }

    /// Builds the component for a description, by its type:
    /// - 1: a decal effect, with its description set from the decals.
    /// - 16: a dynamic particle effect, with its description set from the dynamics.
    /// - 0: repeats `count` times. A particles effect is used when its flag bit 0 is clear; otherwise a model-based effect when its float field is 0.0, else a geometry-sourced effect. Each gets its description. From the second one on, float param 0x101 is set to k times the step. A model-based effect with flag bit 1 is chained after the previous chain system, suppressing emission, and becomes the chain; anything else clears the chain. Each replaces the record's component.
    /// - 2: a visual effect named by the record, at the best matching level of detail, with its description set when found. Its component becomes that effect's component.
    /// - 3 to 15: if the index is 0 or more and within the component descriptions of kind `type - 3`, that is instantiated as the component and flag bit 2 is set. Otherwise returns early, skipping the final step.
    ///   Finally, the record's bit 2 flag follows bit 0 of its first flag field.
    pub fn create_component_from_description(
        &self,
        rec: &DescriptionRec,
        comp: &mut ComponentRec,
        chain: &mut Option<Rc<ModelBasedParticlesEffectObj>>,
    ) {
        match i32::from(rec.byte_18) {
            1 => {
                let e = self.new_decal_effect();
                {
                    let st = self.collection.s.borrow();
                    e.set_description(&st.decals[rec.int_7c.wrap::<usize>()]);
                }
                assign_component(comp, Some(e as Rc<dyn ComponentEffect>));
            }
            16 => {
                let d = self.collection.s.borrow().dynamics[rec.int_7c.wrap::<usize>()].clone();
                let e = self.new_dynamic_particle_effect();
                e.set_description(&d);
                assign_component(comp, Some(e as Rc<dyn ComponentEffect>));
            }
            0 => {
                if rec.word_62 != 0 {
                    let d = self.collection.s.borrow().particles[rec.int_7c.wrap::<usize>()].clone();
                    let mut k: i32 = 0;
                    loop {
                        let (f10, f278) = (d.base.qword_10, d.base.float_278);
                        let (p, mb) = if f10 & 1 == 0 {
                            (PooledParticles::Plain(self.new_particles_effect()), None)
                        } else if f278 == 0.0 {
                            let m = self.new_model_based_particles_effect();
                            (PooledParticles::ModelBased(m.clone()), Some(m))
                        } else {
                            (PooledParticles::Geometry(self.new_geometry_sourced_particles_effect()), None)
                        };
                        pooled_set_description(&p, &d);
                        let c = pooled_component(&p);
                        if k != 0 {
                            let v = i32::from(rec.word_64).wrapping_mul(k).to_f32_lossy();
                            c.set_float_params(VisualEffectParamType(0x101), &[v]);
                        }
                        match mb {
                            Some(m) if rec.dword_20 & 2 != 0 => {
                                if let Some(prev) = chain.as_ref() {
                                    model_based_chain(prev, &m);
                                }
                                *chain = Some(m);
                            }
                            _ => *chain = None,
                        }
                        assign_component(comp, Some(c));
                        k += 1;
                        if k >= i32::from(rec.word_62) {
                            break;
                        }
                    }
                }
            }
            2 => {
                let v = self.new_visual_effect();
                *v.name.borrow_mut() = rec.name.clone();
                let best = {
                    let st = self.collection.s.borrow();
                    let idx: Vec<i32> = st.effect_index.get_all(rec.name.as_str()).copied().collect();
                    best_lod_effect(idx.into_iter(), &st.effects, self.lod_level().cast_unsigned())
                };
                v.st.borrow_mut().manager_slot = best;
                if best >= 0 {
                    let st = self.collection.s.borrow();
                    v.set_description(&st.effects[best.wrap::<usize>()]);
                }
                assign_component(comp, Some(v as Rc<dyn ComponentEffect>));
            }
            t => {
                let kind = t.wrapping_sub(3);
                if (kind.cast_unsigned()) <= 12 {
                    if rec.int_7c < 0 {
                        return;
                    }
                    let d = {
                        let st = self.collection.s.borrow();
                        let descs = &st.components[kind.wrap::<usize>()].descs;
                        if descs.len() as u64 <= rec.int_7c.wrap::<u64>() {
                            return;
                        }
                        descs[rec.int_7c.wrap::<usize>()].clone()
                    };
                    let d = d.expect("null cISC4ComponentDescription (the original crashes)");
                    let c = d.instantiate();
                    assign_component(comp, c);
                    comp.flags |= 2;
                }
            }
        }
        comp.flags = if rec.dword_20 & 1 != 0 { comp.flags | 4 } else { comp.flags & !4 };
    }

    /// 1. Components: one with a description is stopped and released when the reset flag is set or the level leaves its range. A kept one gets its LOD scale updated when the level changed. Kept components are compacted and the tail erased from the back.
    /// 2. With the reset flag: the description index is found again, by name or, when unnamed, by the effect key, at the best matching level.
    /// 3. With a description index of 0 or more: each record with a valid index that entered the level (or is new, or reset) is picked through its random group. A new group draws a uniform random value below 65536; the record whose running weight sum reaches the draw is taken, and the draw becomes 65536. A taken record in the level gets a new component: its record index, the component created from its description, a LOD scale update, its transform, `SetTransforms`, and Start(0) for a new effect or Start(1) otherwise, if the effect is started and not stopping.
    /// 4. Applies params when the effect has any.
    pub fn update_visual_effect(&self, e: &VisualEffect, new_effect: bool) {
        {
            let mut comps = e.components.borrow_mut();
            if !comps.is_empty() {
                let desc_idx = e.st.borrow().manager_slot;
                let mut out = 0usize;
                let mut i = 0usize;
                while i < comps.len() {
                    let f40 = comps[i].effect_index;
                    let mut remove = false;
                    if f40 != -1 {
                        if self.reset_flag() != 0 {
                            remove = true;
                        } else {
                            let st = self.collection.s.borrow();
                            let rec = &st.effects[desc_idx.wrap::<usize>()].descriptions[f40.cast_unsigned() as usize];
                            let zoom = self.lod_current().cast_signed();
                            if zoom < i32::from(rec.byte_60) || zoom >= i32::from(rec.byte_61) {
                                remove = true;
                            } else if zoom != self.lod_previous() {
                                self.update_lod_scale(rec, &comps[i]);
                            }
                        }
                    }
                    if remove {
                        comps[i]
                            .component
                            .as_ref()
                            .expect("null component (the original crashes)")
                            .stop(VisualEffectTransitionType(1));
                        if let Some(c) = comps[i].component.take() {
                            c.release();
                        }
                    } else {
                        if i != out {
                            let src_t = comps[i].transform.clone();
                            let src_c = comps[i].component.clone();
                            let (f40, f44, f48) = (comps[i].effect_index, comps[i].counter, comps[i].flags);
                            let dst = &mut comps[out];
                            dst.transform.assign(&src_t);
                            assign_component_copy(dst, src_c);
                            dst.effect_index = f40;
                            dst.counter = f44;
                            dst.flags = f48;
                        }
                        out += 1;
                    }
                    i += 1;
                }
                while comps.len() > out {
                    comps.pop();
                }
            }
        }
        if self.reset_flag() != 0 {
            let name = e.name.borrow().clone();
            let st = self.collection.s.borrow();
            let lod = self.lod_level().cast_unsigned();
            let best = if name.is_empty() {
                let key = visual_effect_key(e);
                let found = self.effect_key_map.borrow().get(&key).copied();
                best_lod_effect(found.into_iter(), &st.effects, lod)
            } else {
                let idx: Vec<i32> = st.effect_index.get_all(name.as_str()).copied().collect();
                best_lod_effect(idx.into_iter(), &st.effects, lod)
            };
            e.st.borrow_mut().manager_slot = best;
        }
        let idx = e.st.borrow().manager_slot;
        if idx < 0 {
            return;
        }
        let recs: Vec<DescriptionRec> = self.collection.s.borrow().effects[idx.wrap::<usize>()].descriptions.clone();
        let mut chain: Option<Rc<ModelBasedParticlesEffectObj>> = None;
        let mut group = 0u32;
        let mut threshold = 0u32;
        let mut sum = 0u32;
        for (k, rec) in recs.iter().enumerate() {
            let zoom = self.lod_current().cast_signed();
            let in_level = zoom >= i32::from(rec.byte_60) && zoom < i32::from(rec.byte_61);
            if rec.int_7c < 0 {
                continue;
            }
            let prev = self.lod_previous();
            let entered = in_level && (prev < i32::from(rec.byte_60) || prev >= i32::from(rec.byte_61));
            if !(entered || new_effect || self.reset_flag() != 0) {
                continue;
            }
            let g = u32::from(rec.last_tick);
            let taken = if g == 0 {
                true
            } else {
                if group != g {
                    threshold = self.random.borrow_mut().random_uint32_uniform(0x1_0000);
                    sum = 0;
                }
                sum = sum.wrapping_add(u32::from(rec.word_7a));
                if sum >= threshold {
                    threshold = 0x1_0000;
                    true
                } else {
                    false
                }
            };
            group = g;
            if !taken || !in_level {
                continue;
            }
            let c = {
                let mut comps = e.components.borrow_mut();
                comps.push(ComponentRec::default());
                let n = comps.len() - 1;
                comps[n].effect_index = k.trunc::<i32>();
                self.create_component_from_description(rec, &mut comps[n], &mut chain);
                self.update_lod_scale(rec, &comps[n]);
                comps[n].transform.assign(&rec.transform);
                comps[n].component.clone().expect("null component (the original crashes)")
            };
            let mut t = e.xf8.borrow().clone();
            t.generation = 0;
            t.mul_assign(&rec.transform);
            c.set_transforms(&t, &e.world.borrow());
            if e.is_started() && !e.is_stopping() {
                c.start(VisualEffectTransitionType(u32::from(!new_effect)));
            }
        }
        if !e.params.borrow().is_empty() {
            e.apply_params();
        }
    }

    /// While the deferred flag is clear, runs up to 10 rounds while new effects are queued: they are moved to the active list, the new list is emptied, and each is updated as newly activated (which may queue more for the next round).
    pub fn activate_new_visual_effects(&self) {
        if self.deferred_activation() != 0 || self.free_visual.borrow().is_empty() {
            return;
        }
        let mut rounds = 10;
        loop {
            if rounds == 0 {
                return;
            }
            let start = self.active_visual.borrow().len();
            let new = self.free_visual.borrow().clone();
            self.active_visual.borrow_mut().extend_from_slice(&new);
            self.free_visual.borrow_mut().clear();
            if start == self.active_visual.borrow().len() {
                return;
            }
            rounds -= 1;
            let mut i = start;
            loop {
                let idx = self.active_visual.borrow()[i];
                let v = self.visual_effects.borrow()[idx.wrap::<usize>()]
                    .clone()
                    .expect("null cSC4VisualEffect in the pool (the original crashes)");
                self.update_visual_effect(&v, true);
                i += 1;
                if i == self.active_visual.borrow().len() {
                    break;
                }
            }
            if self.free_visual.borrow().is_empty() {
                return;
            }
        }
    }

    /// When the update flag is set, updates every active effect as not new (re-reading the list at each step), then activates new effects.
    pub fn update_active_visual_effects(&self) {
        if self.update_enabled() == 0 {
            return;
        }
        let mut i = 0usize;
        while i < self.active_visual.borrow().len() {
            let idx = self.active_visual.borrow()[i];
            let v = self.visual_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null cSC4VisualEffect in the pool (the original crashes)");
            self.update_visual_effect(&v, false);
            i += 1;
        }
        self.activate_new_visual_effects();
    }

    /// Handles a zoom change using the view units factor and render property float 11; see [`Self::do_zoom_changed_with`].
    pub fn do_zoom_changed(&self, zoom: i32) {
        self.do_zoom_changed_with(zoom, self.view_utilities_f158(), self.render_float(11));
    }

    /// Handles a zoom change: `zoom` is set to the new zoom, `fec8` to `fec4`, and `fec4` to
    /// max(zoom + 1 minus a second stored value, 1). `ff20` is the camera curve (`camera_params`, n
    /// + 1 floats) at `(zoom * 0.25f) * n` (the `flash_floor` index, plus `frac * (next - v)` when
    ///   the fraction is positive; n == 0: the first). The next value is set to `view_f158 *
    ///   render_f11`, then the active visual effects are updated.
    pub fn do_zoom_changed_with(&self, zoom: i32, view_f158: f32, render_f11: f32) {
        self.zoom.set(zoom);
        self.set_lod_previous(self.lod_current().cast_signed());
        let lod = zoom.wrapping_add(1).wrapping_sub(self.lod_offset.get());
        self.set_lod_current(if lod > 0 { lod.cast_unsigned() } else { 1 });
        let v = {
            let cp = self.camera_params.borrow();
            let f = &cp.zoom_heights;
            let n = (f.len().trunc::<u32>()).wrapping_sub(1);
            if n == 0 {
                f[0]
            } else {
                let x = (zoom.to_f32_lossy() * 0.25f32) * n.to_f32_lossy();
                let i = flash_floor(x);
                let frac = x - i.to_f32_lossy();
                let mut v = f[i as usize];
                if frac > 0.0 {
                    let next = f[i.wrapping_add(1) as usize];
                    v += frac * (next - v);
                }
                v
            }
        };
        self.set_camera_zoom_height(v);
        self.set_particle_size_cap(view_f158 * render_f11);
        self.publish_global_params();
        self.update_active_visual_effects();
    }

    /// When the file parser reports changed files: begins a collection, parses effects files, ends the collection, updates active visual effects with the reset flag set, and runs the effects parser's step 18.
    /// Then, with the weather simulator: stores the ambient wind into the wind fields with the middle component zero, and on December 25th enables the snowline state.
    pub fn do_effects_tick(&self) {
        if self.file_parser.borrow().is_some() && self.file_parser_changed() {
            self.begin_collection();
            self.parse_effects_files();
            self.end_collection();
            self.set_reset_flag(1);
            self.update_active_visual_effects();
            self.set_reset_flag(0);
            self.effects_parser_start_test_effects();
        }
        let Some(w) = self.weather_sim.borrow().clone() else { return };
        let wind = Self::ambient_wind(&*w);
        let mut v = self.wind();
        v[0] = wind[0];
        v[1] = 0.0;
        v[2] = wind[1];
        self.set_wind(v);
        self.publish_global_params();
        let (month, day) = self.today();
        if month != 12 || day != 25 {
            return;
        }
        self.set_snowline_state(true);
    }

    /// Stores the render settings: float 3 raw, float 5, float 11 scaled by the view units factor, int 6, and int 7 (which is also the level).
    /// Enables render-to-screen from boolean property 23. Each particles effect gets the vertex buffer extension (boolean 25) when available, else none. The texture binding factory gets float 2 * 1e6, int 3 and int 2.
    /// If the level changed, updates active visual effects with the reset flag set.
    /// With the simulator: the '`atmospheric_effects`' and '`water_effects`' effects are stopped and released when their boolean is off (or the level changed). They are created by name and started when on. Then runs renderer step 20.
    pub fn do_render_properties_changed(&self) {
        let old = self.lod_level();
        self.set_density_bits(self.render_float(3).to_bits());
        self.set_density_blend(self.render_float(5));
        let f = self.view_utilities_f158() * self.render_float(11);
        self.set_particle_size_cap(f);
        self.publish_global_params();
        self.lod_offset.set(self.render_int(6));
        self.set_lod_level(self.render_int(7));
        self.gs2_set_enable_render_to_screen(self.render_bool(23));
        let ext = self.vertex_buffer_extension();
        let with = self.render_bool(25) && ext.is_some();
        let mut i = 0usize;
        while i < self.particles_effects.borrow().len() {
            let p = self.particles_effects.borrow()[i]
                .clone()
                .expect("null cSC4ParticlesEffect in the pool (the original crashes)");
            p.set_vertex_buffer_extension(if with { ext.clone() } else { None });
            i += 1;
        }
        let f2 = f64::from(self.render_float(2)) * 1_000_000.0;
        self.texture_binding_factory(f2, self.render_int(3), self.render_int(2));
        let water = self.render_bool(3);
        let atmos = self.render_bool(4);
        let mut old = old;
        let new = self.lod_level();
        if old != new {
            self.set_reset_flag(1);
            self.update_active_visual_effects();
            self.set_reset_flag(0);
            old = new;
        }
        if self.has_simulator() {
            for (slot, on, name) in [(&self.f1050, atmos, "atmospheric_effects"), (&self.f1058, water, "water_effects")]
            {
                let cur = slot.borrow().clone();
                if let Some(c) = cur
                    && (!on || old != self.lod_level())
                {
                    c.stop(VisualEffectTransitionType(1));
                    let o = slot.borrow_mut().take();
                    if let Some(o) = o {
                        // Kept as a real count (observable): the pools read it.
                        framework::refcount::release(&*o);
                    }
                }
                if on && slot.borrow().is_none() {
                    let mut out = None;
                    let ok = EffectsManagerInterface::create_visual_effect_by_name(self, name, &mut out);
                    *slot.borrow_mut() = out;
                    if ok {
                        let c = slot.borrow().clone().expect("CreateVisualEffect true without an effect");
                        c.start(VisualEffectTransitionType(0));
                    }
                }
            }
        }
        self.renderer_force_full_redraw();
    }

    /// Loads all effects. The '-effects' option: 'off' disables plugins and resources; 'on' or anything else keeps them on. Begins a collection.
    /// With resources on: loads the resource effects with their keys, then the plugin main effects file (parsed when it exists, else render properties are updated). Then loads every effect resource whose group is not 1.
    /// With resources off: loads the config effects file from the data directory, parses effects files, reports progress 2, and runs the effects parser's step 18.
    /// Then ends the collection.
    pub fn load_all_effects(&self) {
        let on = match self.command_line_effects() {
            Some(mut v) => {
                v.make_ascii_lowercase();
                !(v.len() == 3 && v == "off")
            }
            None => true,
        };
        let main_fx = self.plugin_main_fx();
        self.begin_collection();
        let rm = self.has_rm();
        if rm && on {
            self.load_resource_effects((0xea51_18b0, 0xea51_18b1, 1));
            if self.file_exists(&main_fx) {
                self.file_parser_set_parser();
                self.file_parser_add_file(&main_fx, 3);
                self.parse_effects_files();
            } else {
                self.do_render_properties_changed();
            }
        }
        if rm {
            for key in self.resource_effect_keys() {
                if key.2 != 1 {
                    self.load_resource_effects(key);
                }
            }
        }
        if !on {
            self.file_parser_set_parser();
            let config = self.data_config_fx();
            self.file_parser_add_file(&config, 3);
            self.file_parser_add_file(&main_fx, 2);
            self.parse_effects_files();
            self.send_progress_message(2);
            self.effects_parser_start_test_effects();
        }
        self.end_collection();
    }

    /// Runs once. Resets the thread id, progress markers, clock and terrain half extents. Stores the renderer (registered as a view object), the weather simulator and the vertex buffer extension. Creates flash materials and the effect maps. Initialises the file parser and effects parser, reports progress 2 and loads all effects.
    /// Registers message notifications and the cheat codes 'effect' and, with debug functionality, two more. Starts the tick timer and ATM, sets up the game data registry, and reports progress 1. Always returns true.
    pub fn init_impl(&self) -> bool {
        if self.initialized.get() != 0 {
            return true;
        }
        self.initialized.set(1);
        self.set_f10f0(self.current_thread_id());
        self.send_progress_message(1);
        self.send_progress_message(2);
        self.set_anim_time_us(0);
        self.set_anim_time_s(0.0);
        let (cell, nx, nz) = self.terrain_metrics();
        let half = f64::from(cell) * 0.5;
        self.set_cursor_xz([(f64::from(nx) * half).to_f32_lossy(), (f64::from(nz) * half).to_f32_lossy()]);
        let r = self.renderer_add_view_object();
        *self.renderer.borrow_mut() = Some(r);
        *self.weather_sim.borrow_mut() = ctx().try_weather_sim();
        *self.f10e8.borrow_mut() = self.vertex_buffer_extension();
        self.create_flash_materials();
        let maps = EffectMaps::new();
        *self.effect_maps.borrow_mut() = Some(maps.clone());
        maps.init();
        *self.file_parser.borrow_mut() = Some(self.create_file_parser());
        if let Some(fp) = self.file_parser.borrow().clone() {
            fp.init();
        }
        *self.effects_parser.borrow_mut() = Some(self.create_effects_parser());
        self.send_progress_message(2);
        self.load_all_effects();
        self.ms2_add_notifications(SUBSCRIPTIONS);
        if self.ccm_add_notification() {
            self.ccm_register_cheat(CheatCode::Effect);
            if self.debug_functionality_enabled() {
                self.ccm_register_cheat(CheatCode::Snow);
                self.ccm_register_cheat(CheatCode::HeapCheck);
            }
        }
        self.start_tick();
        self.register_game_data();
        self.send_progress_message(1);
        true
    }
}

/// Assigns a component copy. Assigning the same pointer does nothing. Otherwise a counted reference is taken on the source if present, the source is stored, and the old one is released if present.
fn assign_component_copy(dst: &mut ComponentRec, src: Option<Rc<dyn ComponentEffect>>) {
    assign_component(dst, src);
}

// ---- Ficha R-O2-01b: DoMessage, Update, DeactivateUnusedVisualEffects, CreateVisualEffect ----

/// The sort scale and axis depend on the draw context mode (1 to 3): scale {-1, -1, 1} and axis {0, 2, 0}. Other modes use scale 1.0 and axis 2.
const DRAW_SORT_SCALE: [f32; 3] = [-1.0, -1.0, 1.0];
const DRAW_SORT_AXIS: [usize; 3] = [0, 2, 0];
/// Bounding box colour used when drawing: green with alpha 0.3.
const DRAW_BBOX_COLOR: [f32; 4] = [0.0, 1.0, 0.0, 0.3];
/// The particle pools that Update and `DeactivateUnusedVisualEffects` walk.
const POOL_PARTICLES: usize = 0;
const POOL_MODEL_BASED: usize = 1;
const POOL_GEOMETRY: usize = 2;

/// Draw-context values Update reads: the mode, render property booleans 28, 13, 26 and 31, integers 5, floats 3 and 4, bounding box drawing, and the context itself, passed on to terrain maps, particle updates and screen flash drawing.
pub trait EffectsDrawContext {
    fn f18(&self) -> i32;
    fn render_bool(&self, id: u32) -> bool;
    fn render_int(&self, id: u32) -> i32;
    fn render_float(&self, id: u32) -> f32;
    /// Draws a bounding box in the given colour.
    fn draw_bounding_box(&mut self, bbox: &BoundingBox, color: &[f32; 4]);
    /// Returns this context as the draw context used when drawing terrain maps.
    fn as_draw_context(&mut self) -> &DrawContext;
    /// Context passed to a particles effect's update.
    fn particles(&self) -> &dyn crate::particles_effect::ParticlesDrawContext;
    /// The context for `DrawScreenFlashes`.
    fn flashes(&mut self) -> &mut dyn FlashDrawContext;
}

/// Iteration callback for the occupant manager. `data` is the manager itself.
fn insert_occupant_iteration_trampoline(occ: &Rc<dyn OccupantInterface>, manager_ptr: *mut std::ffi::c_void) -> bool {
    // SAFETY: DoMessage passes its own `&EffectsManager`, alive for the whole iteration.
    let mgr = unsafe { &*(manager_ptr as *const EffectsManager) };
    EffectsManager::insert_occupant_iteration_function(occ, mgr)
}

/// Lists what message handling reaches through the global service handles and message pointers.
impl EffectsManager {
    /// Starts a periodic callback timer with the given period, using the manager as its target. The manager keeps itself alive for the timer.
    fn start_tick_timer(&self, period: u32) {
        let keep = self.me.upgrade().map(|m| av_win::rz::KeepAlive::Object(m as Rc<dyn framework::Object>));
        if let Some(t) = self.tick_timer.borrow().as_ref() {
            t.start_periodic(period, keep);
        }
    }
    /// `SL::spOccupantManager` slot 44 IterateOccupants(InsertOccupantIterationFunction, this, 0, 0, 0).
    fn insert_all_occupants(&self) {
        let om = ctx().try_occupant_manager().expect("SL::spOccupantManager null (the original crashes)");
        om.iterate_occupants(
            insert_occupant_iteration_trampoline,
            std::ptr::from_ref::<EffectsManager>(self) as *mut std::ffi::c_void,
            None,
            None,
            0,
        );
    }
    /// Asks `SL::spSC4` whether debug functionality is enabled.
    fn debug_functionality_enabled(&self) -> bool {
        ctx().try_sc4().expect("SL::spSC4 null (the original crashes)").get_debug_functionality_enabled()
    }
    /// The two message pointers point at the previous and current {zoom, rotation} pairs of the camera. They are set by the post-view-change message, which is sent synchronously.
    fn view_words(old_ptr: u64, new_ptr: u64) -> ([i32; 2], [i32; 2]) {
        let read = |n: usize, p: u64| {
            let p = p.wrap::<usize>() as *const i32;
            assert!(!p.is_null(), "GetVoid{n} null (the original dereferences it)");
            // SAFETY: the sender's pair of ints, alive during the synchronous send; the original
            // reads the same, and the pair holds two ints.
            let pair = unsafe { std::slice::from_raw_parts(p, 2) };
            [pair[0], pair[1]]
        };
        (read(1, old_ptr), read(2, new_ptr))
    }
    /// Converts a viewport point into a ray origin and direction using the view utilities.
    fn viewport_ray(x: i32, y: i32) -> ([f32; 3], [f32; 3]) {
        let mut o = [0.0f32; 3];
        let mut d = [0.0f32; 3];
        ctx().view_utilities().viewport_position_to_ray(x, y, &mut o, &mut d);
        (o, d)
    }
    /// The cheat text is split on whitespace into arguments. Quoted arguments are not grouped.
    fn cheat_cmdline(msg: &MessageRef) -> CmdLine {
        let text = msg.get_string().unwrap_or_default();
        CmdLine::new(text.split_whitespace().map(str::to_owned).collect())
    }
}

/// Reference count of a pooled effect as the pool sees it: the strong count of the Rc, excluding the temporary clone `local`. A count of 1 means only the pool holds the effect.
/// Holders release by dropping their Rc, so the count is the Rc's own. Hand-kept AddRef/Release counters never returned to 1, so effects were never freed.
pub(crate) fn pooled_ref_count<T: ?Sized>(local: &Rc<T>) -> usize {
    Rc::strong_count(local) - 1
}

impl EffectsManager {
    /// The particles effect of pool `kind` at `idx`, handed to `f`.
    fn with_pooled_particles<R>(&self, kind: usize, idx: i32, f: impl FnOnce(&ParticlesEffect) -> R) -> R {
        self.with_pooled_effect(kind, idx, |e| f(e.effect()))
    }

    /// The pooled effect as its most derived object, which the base's methods that make virtual
    /// calls take as `this`.
    fn with_pooled_effect<R>(&self, kind: usize, idx: i32, f: impl FnOnce(&dyn ParticlesEffectVirtuals) -> R) -> R {
        match kind {
            POOL_PARTICLES => {
                let e = self.particles_effects.borrow()[idx.wrap::<usize>()]
                    .clone()
                    .expect("null cSC4ParticlesEffect in the pool (the original crashes)");
                f(&*e)
            }
            POOL_MODEL_BASED => {
                let e = self.model_based_effects.borrow()[idx.wrap::<usize>()]
                    .clone()
                    .expect("null particles effect in the pool (the original crashes)");
                f(&*e)
            }
            _ => {
                let e = self.geometry_sourced_effects.borrow()[idx.wrap::<usize>()]
                    .clone()
                    .expect("null particles effect in the pool (the original crashes)");
                f(&*e)
            }
        }
    }

    fn particles_active(&self, kind: usize) -> &RefCell<Vec<i32>> {
        match kind {
            POOL_PARTICLES => &self.active_particles,
            POOL_MODEL_BASED => &self.active_model_based,
            _ => &self.active_geometry_sourced,
        }
    }

    /// Compacts a pool's active list. Unused entries go to the back of the free list; the others move down in order. The end is re-read at every step.
    fn deactivate_pool(active: &RefCell<Vec<i32>>, free: &RefCell<Vec<i32>>, unused: impl Fn(i32) -> bool) {
        let mut r = 0usize;
        let mut w = 0usize;
        loop {
            if r >= active.borrow().len() {
                break;
            }
            let idx = active.borrow()[r];
            if unused(idx) {
                free.borrow_mut().push(idx);
            } else {
                active.borrow_mut()[w] = idx;
                w += 1;
            }
            r += 1;
        }
        if r != w {
            active.borrow_mut().truncate(w);
        }
    }

    /// Compacts the active visual effects list. Clears a running count and sets the deactivating flag while it runs.
    /// Effects still running are counted. Stopped effects held only by the manager lose their components (released from the back), name, effect key (reset to 0) and description (set to -1), and their index goes to the free list.
    /// When any were freed, the particles, model-based, geometry-sourced, dynamic and decal pools free their entries with a count of 1 that are not started. The reference count is read per pool type.
    /// At the end the flag is cleared and new visual effects are activated.
    pub fn deactivate_unused_visual_effects(&self) {
        self.set_running_effect_count(0);
        self.set_deferred_activation(1);
        let freed = Cell::new(false);
        Self::deactivate_pool(&self.active_visual, &self.free_visual_slots, |idx| {
            let e = self.visual_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null cSC4VisualEffect in the pool (the original crashes)");
            if !e.check_if_stopped() {
                self.set_running_effect_count(self.running_effect_count().wrapping_add(1));
                return false;
            }
            if pooled_ref_count(&e) != 1 {
                return false;
            }
            let mut comps = std::mem::take(&mut *e.components.borrow_mut());
            while let Some(rec) = comps.pop() {
                drop(rec);
            }
            e.name.borrow_mut().clear();
            set_visual_effect_key(self, &e, EffectKey { low: 0, high: 0 });
            e.st.borrow_mut().manager_slot = -1;
            freed.set(true);
            true
        });
        if !freed.get() {
            // An early exit shares the same tail: clears the flag and activates new visual effects.
            self.set_deferred_activation(0);
            self.activate_new_visual_effects();
            return;
        }
        Self::deactivate_pool(&self.active_particles, &self.free_particles, |idx| {
            let p = self.particles_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null cSC4ParticlesEffect in the pool (the original crashes)");
            pooled_ref_count(&p) == 1 && !ComponentEffect::is_started(p.effect())
        });
        Self::deactivate_pool(&self.active_model_based, &self.free_model_based, |idx| {
            let p = self.model_based_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null particles effect in the pool (the original crashes)");
            pooled_ref_count(&p) == 1 && !ComponentEffect::is_started(p.effect())
        });
        Self::deactivate_pool(&self.active_geometry_sourced, &self.free_geometry_sourced, |idx| {
            let p = self.geometry_sourced_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null particles effect in the pool (the original crashes)");
            pooled_ref_count(&p) == 1 && !ComponentEffect::is_started(p.effect())
        });
        Self::deactivate_pool(&self.active_dynamic, &self.free_dynamic, |idx| {
            let d = self.dynamic_particle_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null cSC4DynamicParticleEffect in the pool (the original crashes)");
            pooled_ref_count(&d) == 1 && !ComponentEffect::is_started(&*d)
        });
        Self::deactivate_pool(&self.active_decals, &self.free_decals, |idx| {
            let d = self.decal_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null cSC4DecalEffect in the pool (the original crashes)");
            pooled_ref_count(&d) == 1 && !ComponentEffect::is_started(&*d)
        });
        // Clears the flag and activates new visual effects.
        self.set_deferred_activation(0);
        self.activate_new_visual_effects();
    }

    /// The common tail of both `CreateVisualEffect` paths: creates a new visual effect, then sets
    /// its description to `desc`; with a description, sets it and activates the new visual effects;
    /// `*out` is the effect, with a reference added.
    fn finish_create_visual_effect(
        &self,
        desc: i32,
        setup: impl FnOnce(&Rc<VisualEffect>),
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) -> bool {
        let e = self.new_visual_effect();
        setup(&e);
        e.st.borrow_mut().manager_slot = desc;
        if desc >= 0 {
            let d = self.collection.s.borrow().effects[desc.wrap::<usize>()].clone();
            e.set_description(&d);
            self.activate_new_visual_effects();
        }
        *out = Some(e.clone() as Rc<dyn VisualEffectInterface>);
        e.add_ref();
        true
    }

    /// Creates a visual effect by name. Returns false for an empty name. The name is lowercased and used as the collection key.
    /// Picks the best matching level of detail among that name's effects: the highest level not above the current level and above 0. Without one, returns false when the name is not in the map. Otherwise creates a new effect named after the key, with that name's description or none (-1).
    pub fn create_visual_effect_by_name_impl(
        &self,
        name: &str,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) -> bool {
        if name.is_empty() {
            return false;
        }
        let (best, key) = {
            let mut st = self.collection.s.borrow_mut();
            st.key.clear();
            st.key.push_str(name);
            st.key.make_ascii_lowercase();
            let key = st.key.clone();
            let best = best_lod_effect(
                st.effect_index.get_all(key.as_str()).copied(),
                &st.effects,
                self.lod_level().cast_unsigned(),
            );
            if best < 0 && st.effect_index.count(key.as_str()) == 0 {
                return false;
            }
            (best, key)
        };
        self.finish_create_visual_effect(best, |e| *e.name.borrow_mut() = key, out)
    }

    /// Creates a visual effect from an id pair. Returns false when the key is not in the map. The key's effect is used when its level of detail is not above the current level and above 0; otherwise no description (-1) is used. The new effect is given the key.
    pub fn create_visual_effect_by_ids_impl(
        &self,
        a: u32,
        b: u32,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) -> bool {
        let key = EffectKey { low: a, high: b };
        let Some(idx) = self.effect_key_map.borrow().get(&key).copied() else { return false };
        let best = best_lod_effect(
            std::iter::once(idx),
            &self.collection.s.borrow().effects,
            self.lod_level().cast_unsigned(),
        );
        self.finish_create_visual_effect(best, |e| set_visual_effect_key(self, e, key), out)
    }

    /// Handles a message. If its type is in the trigger map, creates that trigger's effect by name and, if it exists, sets its source transform (identity rotation, altitude-based position, scale 1.0, flags) and starts it. The reference is then released.
    /// Then by type (returns true unless noted):
    /// - cursor ray: sets the cursor ray vector params on every started active effect.
    /// - occupant removed or inserted: calls the matching occupant handler.
    /// - tick timer: starts the tick timer (1000 ms) and inserts every occupant.
    /// - sets a flag; sets another flag and updates active visual effects.
    /// - effects tick: runs the effects tick.
    /// - zoom changed (always for the second zoom message, otherwise only when changed) and rotation changed when the rotation changed.
    /// - snowline update, and render properties changed.
    /// - cheats, with debug functionality on: cheat data 1 toggles a flag; the effect cheat runs and its result is returned; the snow cheat runs. Argument 0 is erased first for both.
    /// - animation tick with data 2.
    ///   Types are from the message catalog, checked in order.
    pub fn do_message_typed(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        if !self.trigger_map.borrow().is_empty() {
            let found = self.trigger_map.borrow().get(&ty).copied();
            if let Some(ti) = found {
                let name = self.collection.s.borrow().triggers[ti.wrap::<usize>()].name.clone();
                let mut eff: Option<Rc<dyn VisualEffectInterface>> = None;
                let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager null (the original crashes)");
                if mgr.create_visual_effect_by_name(&name, &mut eff) {
                    let [x, z] = self.cursor_xz();
                    let alt = ctx()
                        .try_terrain_map()
                        .expect("SL::spTerrainMap null (the original crashes)")
                        .get_altitude(x, z);
                    let one = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
                    let t = Transform {
                        generation: 1,
                        flags: 1,
                        rot: Matrix3 {
                            rows: [one, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }],
                        },
                        trans_scale: [x, alt + 4.0, z, 1.0],
                    };
                    let e = eff.as_ref().expect("CreateVisualEffect true without an effect (the original crashes)");
                    e.set_source_transform(&t);
                    e.start(VisualEffectTransitionType::SOFT);
                }
                if let Some(e) = eff {
                    // Kept as a real count (observable): the pools read the effect's count.
                    framework::refcount::release(&*e);
                }
            }
        }
        match_msg!(msg {
            msg::QueryClick(m) => {
                let (o, d) = Self::viewport_ray(m.x, m.z);
                let ray = [Vector3 { x: o[0], y: o[1], z: o[2] }, Vector3 { x: d[0], y: d[1], z: d[2] }];
                let mut i = 0usize;
                while i < self.active_visual.borrow().len() {
                    let e = self.visual_effect(self.active_visual.borrow()[i]);
                    if e.is_started() {
                        e.set_vector_params(VisualEffectParamType(14), &ray);
                    }
                    i += 1;
                }
                true
            }
            msg::OccupantRemoved(m) => {
                self.do_occupant_removed(&m.occupant.expect("the occupant of the notification (the original does not test)"));
                true
            }
            msg::CityPostInit(_) => {
                self.start_tick_timer(1000);
                self.insert_all_occupants();
                true
            }
            msg::CityInitB(_) => {
                self.set_update_enabled(1);
                self.update_active_visual_effects();
                true
            }
            msg::EffectsTick(_) => {
                self.do_effects_tick();
                true
            }
            msg::ViewChanged(_) | msg::PostViewScroll(_) => {
                let (old, new) = Self::view_words(msg.get_data(1), msg.get_data(2));
                if ty == <msg::PostViewScroll as MessageId>::ID || old[0] != new[0] {
                    self.do_zoom_changed(new[0]);
                }
                if old[1] != new[1] {
                    self.do_rotation_changed();
                }
                true
            }
            msg::CityPreShutdown(_) => {
                self.set_ignore_occupants(1);
                true
            }
            msg::Daily(_) => {
                self.update_snowline();
                true
            }
            msg::EffectsParsed(_) => {
                self.do_render_properties_changed();
                true
            }
            msg::Cheat(m) => {
                if !self.debug_functionality_enabled() {
                    return true;
                }
                let mut cmd = Self::cheat_cmdline(msg);
                match CheatCode::from_id(m.cheat_id) {
                    Some(CheatCode::HeapCheck) => {
                        self.set_f10d0(self.f10d0() ^ 1);
                        true
                    }
                    Some(CheatCode::Effect) => {
                        cmd.erase_argument(0);
                        self.do_effect_cheat(&mut cmd)
                    }
                    Some(CheatCode::Snow) => {
                        cmd.erase_argument(0);
                        self.do_snow_cheat(&cmd);
                        true
                    }
                    None => true,
                }
            }
            msg::AnimationTick(m) => {
                self.do_animation_tick(m.elapsed_ms);
                true
            }
            msg::OccupantInserted(m) => {
                self.do_occupant_inserted(&m.occupant.expect("the occupant of the notification (the original does not test)"));
                true
            }
            _ => true,
        })
    }

    /// Whether a paused (no animation time) frame may leave this off-screen effect alone. Model-based and
    /// geometry effects have nothing to advance without time, so they are always left alone; a
    /// particle effect is left alone once it has stopped changing.
    fn skips_paused_culled_update(&self, kind: usize, handle: usize, idx: i32) -> bool {
        if kind == POOL_PARTICLES { self.repeats_last_culled_update(handle, idx) } else { true }
    }

    /// Whether the zero-time update of this off-screen particle effect would change nothing:
    /// the effect is as it was before the previous one. Otherwise its state is remembered.
    fn repeats_last_culled_update(&self, handle: usize, idx: i32) -> bool {
        let state = self.with_pooled_particles(POOL_PARTICLES, idx, settled_state);
        let mut settled = self.settled.borrow_mut();
        let Some(state) = state else {
            settled.remove(&handle);
            return false;
        };
        if settled.get(&handle) == Some(&state) {
            return true;
        }
        settled.insert(handle, state);
        false
    }

    /// Per-frame update. Clears the draw and culled lists, then gathers the started particle, model-based and geometry-sourced effects. An effect without flag 0x10 that lies outside the view frustum is culled. Any other effect joins the draw list, keyed by its position along an axis times a scale plus a description offset, with the axis and scale taken from the description.
    /// The previous frame's particle count is checked against an int and two float render properties to set a budget, and the running count is reset to zero. The draw list is sorted by key. With render bool 13, each drawn effect is updated with the draw context and adds its count to the running total. The culled effects are then updated without a context, from the back. With render bool 26, drawn bounding boxes are outlined.
    /// Started decals are updated and counted, and the draw list size is recorded alongside that count. Screen flashes (when the flash value is above 0 and render bool 31 is set), the lighting tint (when above 0), and deactivation of unused visual effects follow. The frame counters are then reset. Returns true.
    /// Render bool 28 is not used here.
    /// The draw lists hold (pool, index) handles encoded as `kind << 32 | index` rather than effect pointers. The sort only compares keys.
    /// In live play, a frame in which no animation time passes (paused) leaves alone every off-screen effect that has stopped changing: all model-based and geometry effects, and the particle effects that settled.
    pub fn update_with(&self, dc: &mut dyn EffectsDrawContext) -> bool {
        if dc.render_bool(28) {
            return true;
        }
        if self.show_maps() != 0 {
            let maps = self.effect_maps.borrow().clone().expect("effectMaps null (the original crashes)");
            maps.draw_terrain_maps(dc.as_draw_context());
        }
        self.sorted_particles.borrow_mut().clear();
        self.f1088.borrow_mut().clear();
        let p = dc.f18().wrapping_sub(1);
        let (scale, axis) = if (p.cast_unsigned()) <= 2 {
            (DRAW_SORT_SCALE[p.wrap::<usize>()], DRAW_SORT_AXIS[p.wrap::<usize>()])
        } else {
            (1.0f32, 2usize)
        };
        for kind in [POOL_PARTICLES, POOL_MODEL_BASED, POOL_GEOMETRY] {
            let active = self.particles_active(kind);
            let mut i = 0usize;
            while i < active.borrow().len() {
                let idx = active.borrow()[i];
                let handle = (kind << 32) | idx.cast_unsigned() as usize;
                self.with_pooled_particles(kind, idx, |e| {
                    if !ComponentEffect::is_started(e) {
                        return;
                    }
                    let bb = e.bounding_box();
                    let desc = e
                        .description
                        .borrow()
                        .clone()
                        .expect("cSC4ParticlesEffect without description (the original crashes)");
                    if desc.base.qword_0 & 0x10 == 0 {
                        let min = [bb.min.x, bb.min.y, bb.min.z];
                        let max = [bb.max.x, bb.max.y, bb.max.z];
                        if !ctx().view_utilities().is_bounding_box_in_view_frustum(&min, &max) {
                            self.f1088.borrow_mut().push(handle);
                            return;
                        }
                    }
                    let pos = e.st.borrow().emitter_center;
                    let key = pos[axis] * scale + desc.base.float_130;
                    self.sorted_particles.borrow_mut().push((key, handle));
                });
                i += 1;
            }
        }
        let limit = dc.render_int(5).to_f32_lossy();
        let m = dc.render_float(4);
        let count = self.particle_count.get().cast_unsigned().to_f32_lossy();
        let fee0 = f32::from_bits(self.density_bits());
        if count > limit {
            self.set_density_bits((((1.0 - m) * limit / count + m) * fee0).to_bits());
        } else {
            let cap = dc.render_float(3);
            if cap > fee0 {
                let v = ((1.0 - m) * limit + m * count) * fee0;
                self.set_density_bits(v.to_bits());
                if cap * count > v {
                    self.set_density_bits((v / count).to_bits());
                } else {
                    self.set_density_bits(cap.to_bits());
                }
            }
        }
        self.particle_count.set(0);
        self.publish_global_params();
        framework::libcxx::sort_nontrivial(&mut self.sorted_particles.borrow_mut(), |a, b| a.0 < b.0);
        let t = self.anim_time_s();
        let resolve = |h: usize| (h >> 32, (h.trunc::<u32>()).cast_signed());
        let time_stands = t == 0.0 && !framework::clock::deterministic();
        if !time_stands {
            self.settled.borrow_mut().clear();
        }
        if dc.render_bool(13) {
            let drawn: Vec<usize> = self.sorted_particles.borrow().iter().map(|e| e.1).collect();
            for h in drawn {
                let (kind, idx) = resolve(h);
                if time_stands {
                    // Drawing rewrites the bounds: the next off-screen update must run.
                    self.settled.borrow_mut().remove(&h);
                }
                let n = self.with_pooled_effect(kind, idx, |e| {
                    e.effect().update_impl(e, t, Some(dc.particles()));
                    e.effect().sim.particle_count.get()
                });
                self.particle_count.set(self.particle_count.get().wrapping_add(n));
            }
            let culled: Vec<usize> = self.f1088.borrow().clone();
            for &h in culled.iter().rev() {
                let (kind, idx) = resolve(h);
                if time_stands && self.skips_paused_culled_update(kind, h, idx) {
                    continue;
                }
                self.with_pooled_effect(kind, idx, |e| {
                    e.effect().update_impl(e, t, None);
                });
            }
        }
        if dc.render_bool(26) {
            let drawn: Vec<usize> = self.sorted_particles.borrow().iter().map(|e| e.1).collect();
            for h in drawn {
                let (kind, idx) = resolve(h);
                let bb = self.with_pooled_particles(kind, idx, super::particles_effect::ParticlesEffect::bounding_box);
                dc.draw_bounding_box(&bb, &DRAW_BBOX_COLOR);
            }
        }
        self.set_started_decal_count(0);
        let mut i = 0usize;
        while i < self.active_decals.borrow().len() {
            let idx = self.active_decals.borrow()[i];
            let d = self.decal_effects.borrow()[idx.wrap::<usize>()]
                .clone()
                .expect("null cSC4DecalEffect in the pool (the original crashes)");
            if ComponentEffect::is_started(&*d) {
                d.update(t);
                self.set_started_decal_count(self.started_decal_count().wrapping_add(1));
            }
            i += 1;
        }
        self.set_drawn_particle_systems(self.sorted_particles.borrow().len().trunc::<i32>());
        if self.flash_rate() > 0.0 && dc.render_bool(31) {
            self.draw_screen_flashes(dc.flashes(), t);
        }
        if self.f104c() > 0.0 {
            self.update_lighting_tint(t);
        }
        self.deactivate_unused_visual_effects();
        self.set_anim_time_us(0);
        self.set_anim_time_s(0.0);
        true
    }
}

impl Drop for EffectsManager {
    /// Releases the COM members in a fixed order, then drops the vectors and base fields.
    fn drop(&mut self) {
        // Releases kept where the count is behaviour (the driver's, the counted renderer and
        // weather simulator, the visual effects the pools count); the others are the drops.
        if let Some(p) = self.f10e8.get_mut().take() {
            framework::refcount::release(&*p);
        }
        if let Some(p) = self.renderer.get_mut().take() {
            framework::refcount::release(&*p);
        }
        drop(self.effect_maps.get_mut().take());
        for c in [&mut self.f1058, &mut self.f1050] {
            if let Some(p) = c.get_mut().take() {
                framework::refcount::release(&*p);
            }
        }
        drop(self.effects_parser.get_mut().take());
        drop(self.file_parser.get_mut().take());
        if let Some(p) = self.weather_sim.get_mut().take() {
            framework::refcount::release(&*p);
        }
    }
}

/// GeometrySourcedParticlesEffect as ComponentEffect: it overrides none of slots 0..8,
/// so every slot is ParticlesEffect's on the base, which takes this object as `this` for its
/// own virtual calls.
impl ComponentEffect for GeometrySourcedParticlesEffect {
    /// Starts the effect with the given transition.
    fn start(&self, transition: VisualEffectTransitionType) {
        self.base.start_impl(self, transition);
    }
    /// Stops the effect with the given transition.
    fn stop(&self, transition: VisualEffectTransitionType) {
        self.base.stop_impl(self, transition);
    }
    /// Reports whether the effect has been started.
    fn is_started(&self) -> bool {
        self.base.is_started_impl()
    }
    /// Sets the source and effect transforms.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        self.base.set_transforms_impl(source, effect);
    }
    /// Applies the effect over the given number of seconds.
    fn apply_effect(&self, seconds: f32) {
        self.base.apply_effect_impl(seconds);
    }
    /// Sets a float parameter from the given values and returns whether it was accepted.
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        self.base.set_float_params_impl(self, param_type, values)
    }
    /// Sets a parameter from raw pointer values and returns whether it was accepted.
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut std::ffi::c_void]) -> bool {
        self.base.set_void_params_impl(self, param_type, values)
    }
    /// Adds a reference and returns the new count.
    fn add_ref(&self) -> u32 {
        self.base.add_ref_impl()
    }
    /// Releases a reference and returns the remaining count.
    fn release(&self) -> u32 {
        self.base.release_impl(self)
    }
}

/// The 3D view-object subobject, which init registers with the renderer.
impl ViewObject3DInterface for EffectsManager {
    /// Update entry point. Forwards to the manager's main per-frame update.
    fn update(&self, draw_context: &DrawContext) -> bool {
        self.update_with(&mut S3dEffectsDraw(draw_context))
    }
    /// Picking is not supported and always returns false.
    fn pick(
        &self,
        start: &Vector3,
        end: &Vector3,
        draw_context: Option<&DrawContext>,
        out_point: Option<&mut [f32; 3]>,
    ) -> bool {
        EffectsManager::pick(self, start, end, draw_context, out_point)
    }
}

impl Object for EffectsManager {
    // Answers the interfaces this object exposes: the effect-maps interface, the effect-maps object when it supports them, the manager itself, and the effects collection. AddRef counts references on a dedicated counter. Release returns 1 without changing anything.
    // Interface faces are generated from the class description.
    framework::interfaces! { EffectsManager {
        dyn MessageTarget2Interface,
        dyn EffectMapsInterface => |o| o.effect_maps.borrow().clone().map(|m| m as Rc<dyn EffectMapsInterface>),
        dyn Object,
        dyn EffectsManagerInterface,
        dyn EffectsCollectionInterface,
        struct EffectsManager,
    } }
}

/// The concrete class of the manager, keyed by its class ID: test harnesses outside this crate reach the struct through it. Code in this crate uses [`EffectsManager::concrete`].
impl framework::object::InterfaceId for EffectsManager {
    const IID: u32 = 0x4982_2f75;
}
framework::role_slot!(EffectsManager);

/// The effects collection interface subobject. Its begin- and end-collection entries are the manager's own methods.
impl EffectsCollectionInterface for EffectsManager {
    fn begin_collection(&self) {
        EffectsManager::begin_collection(self);
    }
    fn end_collection(&self) {
        EffectsManager::end_collection(self);
    }
    framework::delegate! { to self.collection;
        fn add_effect_description(&self, name: &str, description: &FxEffectDescription);
        fn get_effect_description(&self, name: &str, out: Option<&mut FxEffectDescription>) -> bool;
        fn add_particle_description(&self, name: &str, description: &FxParticlesDescription);
        fn get_particle_description(&self, name: &str, out: Option<&mut FxParticlesDescription>) -> bool;
        fn add_dynamic_particle_description(&self, name: &str, description: &DynamicParticleDescription);
        fn get_dynamic_particle_description(&self, name: &str, out: Option<&mut DynamicParticleDescription>) -> bool;
        fn add_decal_description(&self, name: &str, description: &FxDecalDescription);
        fn get_decal_description(&self, name: &str, out: Option<&mut FxDecalDescription>) -> bool;
        fn add_shake_description(&self, name: &str, description: &FxShakeDescription);
        fn get_shake_description(&self, name: &str, out: Option<&mut FxShakeDescription>) -> bool;
        fn add_light_description(&self, name: &str, description: &FxLightDescription);
        fn get_light_description(&self, name: &str, out: Option<&mut FxLightDescription>) -> bool;
        fn add_component_description(&self, name: Option<&str>, description: Option<&Rc<dyn ComponentDescription>>) -> i32;
        fn get_component_description(&self, name: &str, type_id: u32, out: Option<&mut Option<Rc<dyn ComponentDescription>>>) -> bool;
        fn set_camera_params(&self, params: &CameraParameters);
        fn add_effect_binding(&self, name: &str, group_id: u32, instance_id: u32);
        fn add_message_trigger(&self, trigger: &FxMessageTriggerDescription);
    }
    fn update_effect_priority(&self, name: &str, priority: u32, new_name: &str) -> bool {
        self.collection.update_effect_priority(name, priority, Some(new_name))
    }
}

impl EffectsManagerInterface for EffectsManager {
    /// Initialises the manager by delegating to [`EffectsManager::init_impl`].
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Reports whether a visual effect with the given name exists.
    fn has_visual_effect(&self, name: &str) -> bool {
        self.has_visual_effect_impl(name)
    }
    /// Creates a visual effect by name and returns it through the out parameter on success.
    fn create_visual_effect_by_name(&self, name: &str, out: &mut Option<Rc<dyn VisualEffectInterface>>) -> bool {
        self.create_visual_effect_by_name_impl(name, out)
    }
    /// Creates a visual effect from its two numeric IDs.
    fn create_visual_effect_by_ids(
        &self,
        group: u32,
        instance: u32,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) -> bool {
        self.create_visual_effect_by_ids_impl(group, instance, out)
    }
    /// Writes the statistics string into the output. Delegates to [`Self::stats_string`].
    fn get_stats_string(&self, out: &mut EngineString) {
        *out = EngineString::from_str(&self.stats_string());
    }
    /// Returns the effect maps without adding a reference.
    fn get_effect_maps(&self) -> Option<Rc<dyn EffectMapsInterface>> {
        self.effect_maps.borrow().clone().map(|m| m as Rc<dyn EffectMapsInterface>)
    }
    /// Returns the altitude of the tallest building.
    fn get_tallest_building_altitude(&self) -> f32 {
        self.tallest_building()
    }
}

impl MessageTarget2Interface for EffectsManager {
    /// Handles an incoming message and returns whether it was handled.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

#[cfg(test)]
mod tests_lighting_tint_and_lod;

#[cfg(test)]
mod tests_redo_b_deactivate;

/// The `DrawContext` as [`EffectsDrawContext`] and [`FlashDrawContext`]: each method is the
/// read or the call of the original on the context.
pub struct S3dEffectsDraw<'a>(pub &'a ::av_scene3d::draw_context::DrawContext);

impl S3dEffectsDraw<'_> {
    fn props(&self) -> Rc<dyn RenderPropertiesInterface> {
        self.0.render_properties.borrow().clone().expect("SC4DrawContext +0x50 (cSC4RenderProperties) is null")
    }
    /// Reads the visible terrain centre (x, z) and the metres per viewport unit from the view utilities, via the draw context. Used when drawing screen flashes.
    fn flash_vu(&self) -> [f32; 3] {
        let holder = self.0.view_utilities.borrow().clone().expect("SC4DrawContext +0x28 (SC4ViewUtilities) is null");
        let vu = holder.view_utilities().expect("SC4DrawContext +0x28 is the game's SC4ViewUtilities");
        let c = vu.visible_terrain_center();
        [c[0], c[2], vu.viewport_units_to_world_units(1.0)]
    }
    /// The renderer held by `DrawContext`. Unlike the original game, the stored value there is a
    /// `dyn Any`, the game app's concrete renderer, which this crate cannot name; `SL::spRenderer`
    /// is the same object (`SL::OnView3DInit`), so its methods are called through it.
    fn renderer(&self) -> Rc<dyn Render3DInterface> {
        ctx().try_renderer().expect("SC4DrawContext +0x48 (cSC43DRender) is null")
    }
}

impl EffectsDrawContext for S3dEffectsDraw<'_> {
    fn f18(&self) -> i32 {
        self.0.view_params.get()[5].cast_signed()
    }
    /// Reads a boolean render property by id.
    fn render_bool(&self, id: u32) -> bool {
        self.props().bool_value(id)
    }
    /// Reads an integer render property by id.
    fn render_int(&self, id: u32) -> i32 {
        self.props().int_value(id)
    }
    /// Reads a float render property by id.
    fn render_float(&self, id: u32) -> f32 {
        self.props().float_value(id)
    }
    /// Draws the outline of a bounding box in the given RGBA colour.
    fn draw_bounding_box(&mut self, bbox: &BoundingBox, color: &[f32; 4]) {
        self.0.draw_bounding_box(bbox, color);
    }
    fn as_draw_context(&mut self) -> &DrawContext {
        self.0
    }
    fn particles(&self) -> &dyn crate::particles_effect::ParticlesDrawContext {
        self.0
    }
    fn flashes(&mut self) -> &mut dyn FlashDrawContext {
        self
    }
}

impl FlashDrawContext for S3dEffectsDraw<'_> {
    fn camera_f3e4(&self) -> f32 {
        self.flash_vu()[0]
    }
    fn camera_f3ec(&self) -> f32 {
        self.flash_vu()[1]
    }
    fn camera_f158(&self) -> f32 {
        self.flash_vu()[2]
    }
    /// Writes the driver's viewport width and height into the out parameters.
    fn driver_viewport_size(&mut self, w: &mut i32, h: &mut i32) {
        let (mut a, mut b) = ((*w).cast_unsigned(), (*h).cast_unsigned());
        self.renderer().get_viewport_size(&mut a, &mut b);
        *w = a.cast_signed();
        *h = b.cast_signed();
    }
    /// Applies a packed render state to the draw context.
    fn set_render_state(&mut self, s: &PackedRenderStateBits) {
        self.0.set_render_state(s);
    }
    /// Fills a viewport-space rectangle with an RGBA colour through the driver, passing two flag arguments.
    fn driver_fill_rect(&mut self, rect: &[i32; 4], rgba: &[f32; 4], first_flag: i32, second_flag: i32) {
        let r = IntRect { left: rect[0], top: rect[1], right: rect[2], bottom: rect[3] };
        self.renderer().draw_viewport_rectangle(&r, rgba, first_flag != 0, second_flag != 0);
    }
}

#[cfg(test)]
mod model_based_component_tests;

#[cfg(test)]
mod do_effect_cheat_tests;

#[cfg(test)]
mod tests_paused_culling;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_record_is_send_and_sync() {
        assert_send_sync::<EffectsManagerState>();
    }

    #[test]
    fn constructor_defaults_match_the_original_initial_values() {
        let m = EffectsManager::new();
        assert_eq!(m.lod_level(), 5);
        assert_eq!(m.lod_previous(), -1);
        assert_eq!(m.snow_overlay(), -1);
        assert_eq!(m.snow_line(), 512.0);
        assert_eq!(m.snow_high(), 300.0);
        assert_eq!(m.snow_low(), 600.0);
        assert_eq!(m.snow_fade(), 200.0);
        assert_eq!(m.density_blend(), 1.0);
        assert_eq!(m.update_enabled(), 0);
        assert_eq!(m.wind(), [0.0; 3]);
    }

    #[test]
    fn accessors_round_trip_without_borrow_conflicts() {
        let m = EffectsManager::new();
        m.set_anim_time_us(42);
        m.set_anim_time_s(0.5);
        m.set_wind([1.0, 2.0, 3.0]);
        m.set_cursor_xz(m.cursor_xz().map(|v| v + 1.0));
        m.set_snow_line(m.snow_line() + 1.0);
        assert_eq!(m.anim_time_us(), 42);
        assert_eq!(m.anim_time_s(), 0.5);
        assert_eq!(m.wind(), [1.0, 2.0, 3.0]);
        assert_eq!(m.cursor_xz(), [1.0, 1.0]);
        assert_eq!(m.snow_line(), 513.0);
    }
}
