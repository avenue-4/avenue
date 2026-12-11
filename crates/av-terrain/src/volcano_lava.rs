//! Volcano lava effect: lava flow, scorch decals, steam and fire spread across the terrain.
//! Known deviations:
//! - The terrain field is the concrete terrain type. The city's terrain interface reaches it through
//!   `query_rc` until the terrain type implements the interface (same bridge as `ste_surface_water.rs`).
//! - The surface and per-vertex lava depth fields start zeroed.
//! - solidificationRate is 0 on construction.
//! - Static state lives in a `thread_local`. The initial k* values ([`LavaTuning::INITIAL`]) and the
//!   texture scale table are fixed constants.
//! - Framework services (gradient loader, texture binding factory, tuning exemplar) are looked up through
//!   the context on each call ([`tuning_exemplar`], [`load_color_gradient`], [`texture_binding`]).

use av_api::msg::MessageId;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::RandomIterator;
use ::av_lib::prop_occupant::TerrainDecalObject;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

use crate::terrain::Terrain;
use crate::vert_buf_extn;
use ::av_scene3d::packed_render_state::PackedRenderStateBits as PackedRenderState;
use av_api::msg;
use av_api::services::ctx;
use framework::message2::Subscriptions;
use framework::{match_msg, subscriptions};

/// Message-target interface. Querying it returns the inner sub-object.
pub const IID_VOLCANO_LAVA_MSG_TARGET: u32 = 0x4522_94aa;
/// Mensagens de `DoMessage` e Init.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
pub const MSG_STEAM_ENDED: u32 = <msg::SteamEnded as MessageId>::ID;
pub const MSG_CITY_SHUTDOWN: u32 = <msg::CityPreShutdown as MessageId>::ID;
/// Subscribes to the city's pre-shutdown and the steam-ended messages on init, in that order. Shutdown removes them in the same order.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::CityPreShutdown, msg::SteamEnded];
/// Type and group of the keys of the decals, of the gradient and of the textures (`movabs 0x891b0e1a7ab50e44`).
const KEY_TYPE: u32 = 0x7ab5_0e44;
const KEY_GROUP: u32 = 0x891b_0e1a;
/// `0.00109375f` de AssignSurfaceTextureCoordinates/DrawXSide/DrawZSide.
const K_UV: f32 = 0.00109375;

/// Vértice da superfície: x, y (altura da lava), z, cor (R, G, B, alfa), u, v.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct LavaVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
    pub u: f32,
    pub v: f32,
    pub scale: f32,
    pub padding_1c: i32,
}

impl LavaVertex {
    fn bytes(&self, out: &mut Vec<u8>) {
        for w in [
            self.x.to_bits(),
            self.y.to_bits(),
            self.z.to_bits(),
            u32::from_le_bytes(self.color),
            self.u.to_bits(),
            self.v.to_bits(),
            self.scale.to_bits(),
            self.padding_1c.cast_unsigned(),
        ] {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
}

/// One of the 4 vertices of the side (format 10): x, y, z, color, u, v.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct SideVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// Pairs a vertex with its steam effect.
pub struct SteamEffect {
    pub vertex: i32,
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
}

/// Scorch decal record: the decal and its age in milliseconds.
pub struct DecalInfo {
    pub decal: Option<Rc<TerrainDecalObject>>,
    pub age: u32,
}

/// Os k* de tuning (`ReadTuningParameters`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LavaTuning {
    pub k_lava_color_gradient_map_factor: f32,
    pub k_max_flow_rate: f32,
    pub k_ht_diff_for_max_flow_rate: f32,
    pub k_liquid_to_solid_conversion_factor: f32,
    pub k_min_alpha: u8,
    pub k_min_alpha_depth: f32,
    pub k_max_alpha_depth: f32,
    pub k_scorched_terrain_decal_size: f32,
    pub k_under_water_solidification_multiple: f32,
    pub k_lava_height_burn_threshold: f32,
    pub k_lava_height_deep_fry_threshold: f32,
    pub k_animation_frame_duration: u32,
    pub k_min_amount_for_deposit_to_happen: f32,
    pub k_scorch_decal_life_time: u32,
    pub k_scorch_decal_fade_in_time: f32,
    pub k_scorch_decal_fade_out_time: f32,
}

impl LavaTuning {
    /// Initial values: max flow rate 8e-7, min alpha 20, animation frame duration 80000, scorch decal lifetime 20000000.
    pub const INITIAL: LavaTuning = LavaTuning {
        k_lava_color_gradient_map_factor: 6.4,
        k_max_flow_rate: 8e-7,
        k_ht_diff_for_max_flow_rate: 12.0,
        k_liquid_to_solid_conversion_factor: 0.8,
        k_min_alpha: 20,
        k_min_alpha_depth: 0.6,
        k_max_alpha_depth: 2.0,
        k_scorched_terrain_decal_size: 60.0,
        k_under_water_solidification_multiple: 5.0,
        k_lava_height_burn_threshold: 0.01,
        k_lava_height_deep_fry_threshold: 2.0,
        k_animation_frame_duration: 80000,
        k_min_amount_for_deposit_to_happen: 2.0,
        k_scorch_decal_life_time: 20000000,
        k_scorch_decal_fade_in_time: 2.2,
        k_scorch_decal_fade_out_time: 6.1,
    };
}

/// Texture scale per zoom level: 1, 2, 4, 8, 16.
pub const K_TEXTURE_SCALE: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];

/// O buffer de cor do gradiente: a altura e `GetPixel(x, y)`.
pub trait LavaColorBuffer {
    fn height(&self) -> i32;
    fn get_pixel(&self, x: u32, y: u32) -> u32;
}

/// The 3D texture binding as the lava reads it: the ids per frame, and the number of frames.
pub trait LavaTexBinding {
    fn texture(&self, frame: usize) -> u32;
    fn count(&self) -> u32;
}

/// cISCPropertyHolder + `cSCPropertyHelp::GetPropertyValue` (deixa o valor intacto se faltar).
pub trait LavaPropertyHolder {
    fn get_f32(&self, id: u32, v: &mut f32) -> bool;
    fn get_u32(&self, id: u32, v: &mut u32) -> bool;
    fn get_u8(&self, id: u32, v: &mut u8) -> bool;
}

/// Property holder over the tuning exemplar. Reads floats, unsigned ints and bytes through the shared property helper.
struct SlLavaHolder(Rc<dyn PropertyHolderInterface>);

impl LavaPropertyHolder for SlLavaHolder {
    fn get_f32(&self, id: u32, v: &mut f32) -> bool {
        ::av_lib::property::PropertyHelp::get_property_value_float32(&*self.0, id, v)
    }
    fn get_u32(&self, id: u32, v: &mut u32) -> bool {
        ::av_lib::property::PropertyHelp::get_property_value_uint32(&*self.0, id, v)
    }
    fn get_u8(&self, id: u32, v: &mut u8) -> bool {
        ::av_lib::property::PropertyHelp::get_property_value_uint8(&*self.0, id, v)
    }
}

/// The gradient's BufferInterface (`GetHeight`, `GetPixel`), graphic's.
struct SlLavaBuffer(Rc<dyn graphic::buffer::BufferInterface>);

impl LavaColorBuffer for SlLavaBuffer {
    fn height(&self) -> i32 {
        self.0.height().cast_signed()
    }
    fn get_pixel(&self, x: u32, y: u32) -> u32 {
        self.0.get_pixel(x, y)
    }
}

/// The `TextureBindingRef`: the ids, and the count.
struct SlLavaBinding(Rc<TextureBindingRef>);

impl LavaTexBinding for SlLavaBinding {
    fn texture(&self, frame: usize) -> u32 {
        self.0.texture(frame)
    }
    fn count(&self) -> u32 {
        self.0.textures().len().trunc::<u32>()
    }
}

/// Gets the tuning exemplar resource for the key from the resource manager and takes its property-holder interface (exemplar IID 0xa52160f5). The property-holder conversion is taken without a check.
fn tuning_exemplar(key: &PersistResourceKey, iid: u32) -> Option<Rc<dyn LavaPropertyHolder>> {
    debug_assert_eq!(iid, <dyn ResExemplarInterface as framework::object::InterfaceId>::IID);
    let ex = av_iface::sl::get_resource::<dyn ResExemplarInterface>(key)?;
    let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original does not test)");
    Some(Rc::new(SlLavaHolder(h)))
}

/// Loads the color gradient buffer for the key through the class factory, creating it from the resource with flag 1 and size 8, using the terrain view's buffer convention.
/// Outer None: no class. Inner None: the load failed.
// The documented outer/inner `None` distinction is part of the contract.
#[allow(clippy::option_option)]
fn load_color_gradient(key: &PersistResourceKey) -> Option<Option<Rc<dyn LavaColorBuffer>>> {
    let gimex = ctx().create::<dyn GimexFactoryInterface>(0xa2ff_b5d3)?;
    let mut out: Option<Rc<dyn graphic::buffer::BufferInterface>> = None;
    let mut k = *key;
    gimex.create_from_resource(
        (&raw mut k).cast::<std::ffi::c_void>(),
        1,
        (&raw mut out).cast::<std::ffi::c_void>(),
        8,
    );
    Some(out.map(|b| Rc::new(SlLavaBuffer(b)) as Rc<dyn LavaColorBuffer>))
}

/// Texture binding factory from the system service pointer. Creates the binding for the key.
fn texture_binding(key: &PersistResourceKey) -> Option<Rc<dyn LavaTexBinding>> {
    let f = ctx().try_texture_binding_factory()?;
    let b = f.get_binding_by_key(key);
    b.map(|b| Rc::new(SlLavaBinding(b)) as Rc<dyn LavaTexBinding>)
}

/// What the drawing functions use of the `DrawContext` (the av_scene3d does not yet have these methods).
pub trait LavaDrawContext {
    /// Zoom of the `DrawContext`.
    fn zoom(&self) -> i32;
    /// The view utilities of the draw context + `off`,
    /// read as a float.
    fn view_utilities_f32(&self, off: usize) -> f32;
    fn set_texture(&self, tex: u32, stage: u32);
    fn set_self_lit_shade(&self, c: &Vector3);
    fn reset_shade(&self);
    /// SetVertexBuffer(eGDVertexFormat, unsigned, void const*): `verts` starts at the 1st vertex.
    fn set_vertex_buffer(&self, format: u32, count: u32, verts: &[LavaVertex]);
    /// DrawPrimsIndexed(eGDPrimType, int, unsigned short const*).
    fn draw_prims_indexed(&self, prim: u32, count: i32, indices: &[u16]);
    /// DrawPrims(eGDPrimType, eGDVertexFormat, unsigned, void const*).
    fn draw_prims(&self, prim: u32, format: u32, count: u32, verts: &[SideVertex]);
    /// `DrawContext::SetRenderState(PackedRenderStateBits` const&) (Update).
    fn set_render_state(&self, state: &PackedRenderState);
    /// `DrawContext::ResetModelViewTransform()` (Update).
    fn reset_model_view_transform(&self);
    /// Graphics driver of the draw context, passed to the vertex buffer extension lookup.
    fn gdriver(&self) -> Rc<dyn Object>;
}

/// The `DrawContext` as the lava's Update uses it: each method is the read or the call of the
/// original on the context.
impl LavaDrawContext for ::av_scene3d::draw_context::DrawContext {
    fn zoom(&self) -> i32 {
        self.view_params.get()[4].cast_signed()
    }
    /// Reads a float at the given offset in the draw context's view utilities.
    /// Update reads the clipped frustum box and the visible terrain min/max x/z.
    fn view_utilities_f32(&self, off: usize) -> f32 {
        let vu = self.view_utilities.borrow().clone().expect("SC4DrawContext +0x28 (SC4ViewUtilities) is null");
        let v = vu.view_utilities().expect("SC4DrawContext +0x28 is not the SC4ViewUtilities of cSC43DRender");
        let (min, max) = v.view_frustum_box();
        match off {
            0x98 => min[0],
            0xa0 => min[2],
            0xa4 => max[0],
            0xac => max[2],
            0x3f4 => v.view_rect().x1,
            0x3f8 => v.view_rect().y1,
            0x3fc => v.view_rect().x2,
            0x400 => v.view_rect().y2,
            _ => panic!("SC4ViewUtilities +{off:#x}: an offset that cSTEVolcanoLava does not read"),
        }
    }
    /// Binds a texture to a stage on the draw context.
    fn set_texture(&self, tex: u32, stage: u32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, tex.cast_signed(), stage.cast_signed());
    }
    /// Sets the self-lit shade color on the draw context.
    fn set_self_lit_shade(&self, c: &Vector3) {
        ::av_scene3d::draw_context::DrawContext::set_self_lit_shade(self, c);
    }
    /// Resets the shade on the draw context.
    fn reset_shade(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_shade(self);
    }
    /// Sets the vertex buffer format, count and vertices on the draw context.
    fn set_vertex_buffer(&self, format: u32, count: u32, verts: &[LavaVertex]) {
        assert!(verts.len() >= count as usize, "SetVertexBuffer: {count} vertices of {}", verts.len());
        // SAFETY: LavaVertex is #[repr(C)] (32 B, the original's layout) and `verts` lives until the following
        // DrawPrimsIndexed calls (Update draws with the instance's buffer borrowed).
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(
                self,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
    /// Draws indexed primitives of the given type and count from the index buffer.
    fn draw_prims_indexed(&self, prim: u32, count: i32, indices: &[u16]) {
        ::av_scene3d::draw_context::DrawContext::draw_prims_indexed(self, prim, count, indices);
    }
    /// Draws primitives of the given type, vertex format and count from the vertices.
    fn draw_prims(&self, prim: u32, format: u32, count: u32, verts: &[SideVertex]) {
        assert!(verts.len() >= count as usize, "DrawPrims: {count} vertices of {}", verts.len());
        // SAFETY: SideVertex is #[repr(C)] (format 10), alive during the call.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::draw_prims_buffer(
                self,
                prim,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
    /// Applies a packed render state on the draw context.
    fn set_render_state(&self, state: &PackedRenderState) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, state);
    }
    /// Resets the model-view transform on the draw context.
    fn reset_model_view_transform(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Graphics driver of the render.
    fn gdriver(&self) -> Rc<dyn Object> {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (driver) is null") as Rc<dyn Object>
    }
}

/// Os estáticos de VolcanoLava.
#[derive(Default)]
pub struct LavaStatics {
    pub sb_inited: bool,
    pub color_gradient_buf: Option<Rc<dyn LavaColorBuffer>>,
    pub s_color_gradient_buf_ht: i32,
    pub surface_tex_binding: [Option<Rc<dyn LavaTexBinding>>; 5],
    pub side_tex_binding: Option<Rc<dyn LavaTexBinding>>,
    pub s_triangle_indices: Vec<u16>,
    pub s_tri_index_cell_count_x: i32,
    /// Os k*: None = os valores iniciais do __DATA ([`LavaTuning::INITIAL`]).
    pub tuning: Option<LavaTuning>,
    /// Texture scale: None uses the default table.
    pub texture_scale: Option<[f32; 5]>,
    /// sbRenderStateObjectInited / sPackedRenderState (Update).
    pub sb_render_state_object_inited: bool,
    pub s_packed_render_state: PackedRenderState,
}

thread_local! {
    pub static STATICS: RefCell<LavaStatics> = RefCell::new(LavaStatics::default());
}

pub fn tuning() -> LavaTuning {
    STATICS.with(|s| s.borrow().tuning).unwrap_or(LavaTuning::INITIAL)
}
pub fn set_tuning(t: LavaTuning) {
    STATICS.with(|s| s.borrow_mut().tuning = Some(t));
}
fn texture_scale(zoom: i32) -> f32 {
    let t = STATICS.with(|s| s.borrow().texture_scale).unwrap_or(K_TEXTURE_SCALE);
    t[i64::from(zoom).wrap::<usize>()]
}
fn surface_binding(i: i32) -> Option<Rc<dyn LavaTexBinding>> {
    STATICS.with(|s| s.borrow().surface_tex_binding[i64::from(i).wrap::<usize>()].clone())
}

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The view utilities zoom global: the port does not yet have this global, so it is the null
/// branch (0).
fn view_utilities_zoom() -> i32 {
    0
}

/// Terrain cell width.
fn terrain_cell_width(t: &Terrain) -> f32 {
    t.cell_width()
}

/// The terrain behind the city's terrain interface.
fn concrete_terrain(t: &Rc<dyn TerrainInterface>) -> Option<Rc<Terrain>> {
    Terrain::concrete(t)
}

/// `floor` do SSE do original: `(x - 0.5) + 12582912.0f`, bits - 0x4b400000, e +1 se for igual a x.
fn sse_floor(x: f32) -> i32 {
    let r = ((x + -0.5f32) + 12582912.0f32).to_bits().cast_signed();
    let lo = r.wrapping_sub(0x4b40_0000);
    let hi = r.wrapping_sub(0x4b40_0000 - 1);
    if hi.to_f32_lossy() == x { hi } else { lo }
}
/// `ceil` do SSE do original: `(x + 0.5) + 12582912.0f`, bits - 0x4b400000, e -1 se for igual a x.
fn sse_ceil(x: f32) -> i32 {
    let r = ((x + 0.5f32) + 12582912.0f32).to_bits().cast_signed();
    let hi = r.wrapping_sub(0x4b40_0000);
    let lo = r.wrapping_sub(0x4b40_0000 + 1);
    if lo.to_f32_lossy() == x { lo } else { hi }
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// `SL::spRenderer` como Render3DInterface.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Animation tick manager from the framework's system service. None if the service is missing.
fn atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_api::services::ctx().try_animation_tick_manager()
}

fn rect0() -> GridRect<i32> {
    GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }
}

/// Plain-data state grouped for `Send + Sync`.
pub struct VolcanoLavaState {
    pub inited: u8,
    pub tickable_added: u8,
    pub view_object_added: u8,
    pub cell_width: f32,
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    pub block_count_x: i32,
    pub block_count_z: i32,
    pub max_block_x: i32,
    pub max_block_z: i32,
    pub vert_count_x: i32,
    pub vert_count_z: i32,
    pub surface: Vec<LavaVertex>,
    pub lava_depth: Vec<f32>,
    pub source_rect: GridRect<i32>,
    pub extent_rect: GridRect<i32>,
    pub visible_rect: GridRect<i32>,
    pub draw_rect: GridRect<i32>,
    pub burning: i32,
    pub random: Random,
    pub side_vertices: [SideVertex; 4],
    pub lava_production_rate: f32,
    pub solidification_rate: f32,
    pub texture_zoom: i32,
    pub frame_time: u32,
    pub frame: u32,
    pub random_iterator: RandomIterator,
    pub burn_radius: i32,
    pub redisplay_counter: i32,
}

impl Default for VolcanoLavaState {
    fn default() -> Self {
        Self {
            inited: 0,
            tickable_added: 0,
            view_object_added: 0,
            cell_width: 0.0,
            cell_count_x: 0,
            cell_count_z: 0,
            block_count_x: 0,
            block_count_z: 0,
            max_block_x: 0,
            max_block_z: 0,
            vert_count_x: 0,
            vert_count_z: 0,
            surface: Vec::new(),
            lava_depth: Vec::new(),
            source_rect: rect0(),
            extent_rect: rect0(),
            visible_rect: rect0(),
            draw_rect: rect0(),
            burning: 0,
            random: Random::new(u32::MAX),
            side_vertices: [SideVertex::default(); 4],
            lava_production_rate: f32::from_bits(0x36a7_c5ac),
            solidification_rate: 0.0,
            texture_zoom: 0,
            frame_time: 0,
            frame: 0,
            random_iterator: RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..RandomIterator::default() },
            burn_radius: 7,
            redisplay_counter: 100,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<VolcanoLavaState>();
};

/// VolcanoLava (sizeof 0x1d0). Offsets nos comentários.
pub struct VolcanoLava {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): `&self` methods hand the object
    /// out (message target, view object); no `Rc` reaches them. Legacy the interface lookup form too:
    /// the game queries terrain objects through `&dyn` (COM pass 3).
    me: Weak<Self>,
    pub st: RefCell<VolcanoLavaState>,
    /// O terreno; o gerenciador de efeitos.
    pub terrain: RefCell<Option<Rc<Terrain>>>,
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// A map from int to steam effect; a map from int to decal info.
    pub steam_effects: RefCell<BTreeMap<i32, SteamEffect>>,
    pub decals: RefCell<BTreeMap<i32, DecalInfo>>,
    /// The fire disaster manager (`DisasterManagerFireInterface`).
    pub fire_manager: RefCell<Option<Rc<dyn DisasterManagerFireInterface>>>,
}

impl VolcanoLava {
    /// Creates a volcano lava with flags 0, a random seeded -1, lava production rate 0x36a7c5ac, empty maps,
    /// and an iterator with the first three fields = 1 and step 1. The burn radius is 7 and the next field is 100.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(VolcanoLavaState::default()),
            terrain: RefCell::new(None),
            effects_manager: RefCell::new(None),
            steam_effects: RefCell::new(BTreeMap::new()),
            decals: RefCell::new(BTreeMap::new()),
            fire_manager: RefCell::new(None),
        })
    }

    fn terrain(&self) -> Rc<Terrain> {
        self.terrain.borrow().clone().expect("cSTEVolcanoLava +0x28 null")
    }
    fn alt(t: &Terrain, i: i64) -> f32 {
        t.vertices.borrow()[i.wrap::<usize>()].altitude
    }
    fn alpha(&self, i: i64) -> u8 {
        self.st.borrow().surface[i.wrap::<usize>()].color[3]
    }
    fn fire(&self) -> Rc<dyn DisasterManagerFireInterface> {
        self.fire_manager.borrow().clone().expect("cSTEVolcanoLava +0x180 null")
    }
    fn block_key(&self, x: i32, z: i32) -> i32 {
        let (zz, xx) = (z / 4, x / 4);
        let st = self.st.borrow();
        xx.min(st.max_block_x) + zz.min(st.max_block_z) * st.block_count_x
    }

    /// Adds a scorch decal for each 4x4 vertex block that has none. The decal fades in from 0 to 1, is placed at (x*w, altitude, z*w) with age 0, and is added to the occupant manager.
    pub fn add_decal(&self, x: i32, z: i32) {
        let key = self.block_key(x, z);
        if self.decals.borrow().contains_key(&key) {
            return;
        }
        let t = tuning();
        let rk = PersistResourceKey { type_id: KEY_TYPE, group_id: KEY_GROUP, instance_id: 0x0999_d1b7 };
        // The whole object (`new PropOccupantTerrainDecal`): the decal's virtual calls reach it.
        let decal = TerrainDecalObject::new();
        decal.decal.init(&*decal);
        decal.decal.set_decal_texture(&rk, t.k_scorched_terrain_decal_size);
        decal.decal.set_opacity_fade(
            &*decal,
            t.k_scorch_decal_fade_in_time,
            PropOccupantTerrainDecalCompletionAction(0),
            0.0,
            1.0,
        );
        let fz = z.to_f32_lossy();
        let (vert_count_x, cell_width) = {
            let st = self.st.borrow();
            (st.vert_count_x, st.cell_width)
        };
        let i = z.wrapping_mul(vert_count_x).wrapping_add(x);
        let fx = x.to_f32_lossy();
        let w = cell_width;
        let px = fx * w;
        let pz = fz * w;
        let py = self.terrain().get_altitude_by_index(i);
        decal.decal.prop.place_in_occupant_manager(&*decal, true);
        decal.decal.set_position(&[px, py, pz]);
        self.decals.borrow_mut().insert(key, DecalInfo { decal: Some(decal), age: 0 });
    }

    /// Adds a "`lava_meets_water`" steam effect for each block key that has none and stores {vertex, effect}. Sends the steam message with the key, places it at (x*w, water level, z*w) and starts it at 0.
    pub fn add_steam_effect(&self, x: i32, z: i32) {
        let key = self.block_key(x, z);
        if self.steam_effects.borrow().contains_key(&key) {
            return;
        }
        let (vert_count_x, cell_width) = {
            let st = self.st.borrow();
            (st.vert_count_x, st.cell_width)
        };
        let vertex = vert_count_x.wrapping_mul(z).wrapping_add(x);
        let mut eff: Option<Rc<dyn VisualEffectInterface>> = None;
        let mgr = self.effects_manager.borrow().clone().expect("cSTEVolcanoLava +0x30 null");
        if !mgr.create_visual_effect_by_name("lava_meets_water", &mut eff) {
            return;
        }
        self.steam_effects.borrow_mut().insert(key, SteamEffect { vertex, effect: eff.clone() });
        let eff = eff.expect("CreateVisualEffect without effect");
        eff.set_finish_notify_message(MSG_STEAM_ENDED, key.cast_unsigned());
        let w = cell_width;
        let px = x.to_f32_lossy() * w;
        let pz = z.to_f32_lossy() * w;
        let py = self.terrain().get_water_level_by_index(vertex);
        let tr = Transform {
            generation: 1,
            flags: 1,
            rot: Matrix3 {
                rows: [
                    Vector3 { x: 1.0, y: 0.0, z: 0.0 },
                    Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                    Vector3 { x: 0.0, y: 0.0, z: 1.0 },
                ],
            },
            trans_scale: [px, py, pz, 1.0],
        };
        eff.set_source_transform(&tr);
        eff.start(VisualEffectTransitionType(0));
    }

    /// Texture coordinates: u = x * s and v = z * s, where s = `texture_scale`[zoom] * 0.00109375.
    pub fn assign_surface_texture_coordinates(&self, zoom: i32) {
        let (vert_count_x, vert_count_z) = {
            let st = self.st.borrow();
            (st.vert_count_x, st.vert_count_z)
        };
        if vert_count_z <= 0 {
            return;
        }
        let s = texture_scale(zoom) * K_UV;
        let mut st = self.st.borrow_mut();
        let mut row = 0;
        loop {
            let w = vert_count_x;
            let mut col = 0;
            while col < vert_count_x {
                let i = (i64::from(w) * i64::from(row) + i64::from(col)).wrap::<usize>();
                st.surface[i].u = st.surface[i].x * s;
                st.surface[i].v = st.surface[i].z * s;
                col += 1;
            }
            row += 1;
            if row >= vert_count_z {
                break;
            }
        }
    }

    /// Sets nearby flammable cells on fire. Steps the random iterator f1c8²/6 times and ignites each flammable cell it reaches (IgniteCell(x, z, false, true, 0)). Resets the iterator with false at the end.
    pub fn burn_surrounding_stuff(&self) {
        let burn_radius = self.st.borrow().burn_radius;
        let n = (burn_radius.cast_unsigned()).wrapping_mul(burn_radius.cast_unsigned());
        if n < 6 {
            return;
        }
        let steps = n / 6;
        let flam = ctx().try_flammability_sim();
        for _ in 0..steps {
            let cell = {
                let mut st = self.st.borrow_mut();
                let it = &mut st.random_iterator;
                if it.valid == 2 {
                    it.reset(false);
                    None
                } else if it.flags == 0 {
                    let len = it.cells.len().trunc::<i32>();
                    let idx = it.counter_30;
                    if idx < len {
                        it.counter_30 = idx + 1;
                        let c = it.cells[i64::from(idx).wrap::<usize>()];
                        if idx + 1 == len {
                            it.valid = 2;
                        }
                        Some((i32::from(c >> 8), i32::from(c.trunc::<u8>())))
                    } else {
                        it.valid = 2;
                        it.reset(false);
                        None
                    }
                } else {
                    let idx = it.counter_30;
                    it.counter_30 = idx.wrapping_add(1);
                    if idx < it.modulus {
                        let left = it.rect.left;
                        let r = it.step.wrapping_add(it.current) % it.modulus;
                        it.current = r;
                        let width = 1 - left + it.rect.right;
                        let x = r % width + left;
                        let z = r / width + it.rect.top;
                        if idx.wrapping_add(1) == it.modulus {
                            it.valid = 2;
                        }
                        Some((x, z))
                    } else {
                        it.valid = 2;
                        it.reset(false);
                        None
                    }
                }
            };
            if let Some((x, z)) = cell {
                let f = flam.clone().expect("SL::spFlammabilitySim null");
                if f.is_cell_flammable(x, z) {
                    self.fire().ignite_cell(x.cast_unsigned(), z.cast_unsigned(), false, true, 0);
                }
            }
        }
    }

    /// Computes the bound rectangle from the visible terrain min/max (divided by 16), rounded outward with floor/ceil and padded by 12 cells.
    pub fn compute_bound_rect_based_on_terrain_visibility(&self, ctx: &dyn LavaDrawContext, r: &mut GridRect<i32>) {
        let a = ctx.view_utilities_f32(0x3f4) * 0.0625;
        let b = ctx.view_utilities_f32(0x3f8) * 0.0625;
        let c = ctx.view_utilities_f32(0x3fc) * 0.0625;
        let d = ctx.view_utilities_f32(0x400) * 0.0625;
        r.x1 = sse_floor(a).wrapping_sub(12);
        r.y1 = sse_floor(b).wrapping_sub(12);
        r.x2 = sse_ceil(c).wrapping_add(12);
        r.y2 = sse_ceil(d).wrapping_add(12);
    }

    /// Computes the visible rectangle in cells (divided by 16) from the clipped frustum box. Lower bounds are floored and clamped to >= 0. Upper bounds are ceiled and clamped to the view's upper limits.
    pub fn compute_visible_rect(&self, ctx: &dyn LavaDrawContext, r: &mut GridRect<i32>) {
        let v = sse_floor(ctx.view_utilities_f32(0x98) * 0.0625);
        r.x1 = if v < 0 { 0 } else { v };
        let v = sse_floor(ctx.view_utilities_f32(0xa0) * 0.0625);
        r.y1 = if v < 0 { 0 } else { v };
        let v = sse_ceil(ctx.view_utilities_f32(0xa4) * 0.0625);
        r.x2 = v.min(self.st.borrow().cell_count_x);
        let v = sse_ceil(0.0625 * ctx.view_utilities_f32(0xac));
        r.y2 = v.min(self.st.borrow().cell_count_z);
    }

    /// Creates the burn-around region: the square of the burn radius around (x, z), clipped to the city,
    /// becomes the iterator's rectangle (right/bottom >= left/top). Resets the iterator with true.
    pub fn create_burn_around_region(&self, x: i32, z: i32) {
        let (cell_count_x, cell_count_z, burn_radius) = {
            let st = self.st.borrow();
            (st.cell_count_x, st.cell_count_z, st.burn_radius)
        };
        let city = GridRect { x1: 0, y1: 0, x2: cell_count_x - 1, y2: cell_count_z - 1 };
        let r = burn_radius;
        let sq = GridRect { x1: x - r, y1: z - r, x2: x + r, y2: z + r };
        let mut out = sq;
        out.intersect_rect(&sq, &city);
        let mut st = self.st.borrow_mut();
        let it = &mut st.random_iterator;
        if it.flags != 0 {
            it.flags = 0;
            it.state = 1;
        }
        it.rect.left = out.x1;
        it.rect.top = out.y1;
        it.rect.right = out.x2;
        it.rect.bottom = out.y2;
        if out.x1 > out.x2 {
            it.rect.right = out.x1;
        }
        if out.y2 < out.y1 {
            it.rect.bottom = out.y1;
        }
        it.state = 1;
        it.reset(true);
    }

    /// Returns the neighbor with the largest drop in lava plus terrain height. Even-indexed neighbors (0, 2, 4, 6) are considered first. A diagonal (odd) neighbor wins only if its drop exceeds the best drop times sqrt(2). Returns -1 if none qualifies.
    pub fn get_neighbor_with_lowest_lava_level(&self, i: i32) -> i32 {
        let t = self.terrain();
        let w = self.st.borrow().vert_count_x;
        let mask = t.get_neighbors(i % w, i / w).trunc::<u8>();
        let off = t.neighbor_offsets.get();
        let st = self.st.borrow();
        let ii = i64::from(i);
        let h = st.lava_depth[ii.wrap::<usize>()] + Self::alt(&t, ii);
        let mut best = 0.0f32;
        let mut dir = -1;
        let mut k = 0;
        while k <= 7 {
            if (mask >> k) & 1 != 0 {
                let j = i64::from(off[k.wrap::<usize>()]) + ii;
                let d = h - (st.lava_depth[j.wrap::<usize>()] + Self::alt(&t, j));
                if d > best {
                    best = d;
                    dir = k;
                }
            }
            k += 2;
        }
        let mut best2 = best * 1.4142135f32;
        for k in [1, 3, 5, 7] {
            if (mask >> k) & 1 != 0 {
                let j = i64::from(off[k.wrap::<usize>()]) + ii;
                let d = h - (st.lava_depth[j.wrap::<usize>()] + Self::alt(&t, j));
                if d > best2 {
                    best2 = d;
                    dir = k;
                }
            }
        }
        dir
    }

    /// Sets things on fire when the height (q1 + q2) crosses the burn threshold (`IgniteCell`) or the deep-fry threshold (`QuickBurnCell`). The vertex's four flammable cells catch fire, each followed by SetCause(3).
    pub fn set_things_on_fire(&self, i: i32, q1: f32, q2: f32) {
        let h = q2 + q1;
        let t = tuning();
        let burn;
        let thr = t.k_lava_height_burn_threshold;
        if thr > q1 && h >= thr {
            burn = true;
        } else {
            let thr2 = t.k_lava_height_deep_fry_threshold;
            if thr2 > q1 && h >= thr2 {
                burn = false;
            } else {
                return;
            }
        }
        let w = self.st.borrow().vert_count_x;
        let cz = i / w;
        let cx = i - w * cz;
        let flam = ctx().try_flammability_sim();
        let mut x = cx - 1;
        loop {
            let mut z = cz - 2;
            loop {
                z += 1;
                let f = flam.clone().expect("SL::spFlammabilitySim null");
                if f.is_cell_flammable(x, z) {
                    let fire = self.fire();
                    if burn {
                        fire.ignite_cell(x.cast_unsigned(), z.cast_unsigned(), false, true, 0);
                    } else {
                        fire.quick_burn_cell(x.cast_unsigned(), z.cast_unsigned());
                    }
                    fire.set_cause(3);
                }
                if z >= cz {
                    break;
                }
            }
            let more = x < cx;
            x += 1;
            if !more {
                break;
            }
        }
    }

    /// True when the lava is above the minimum deposit amount at a water vertex whose level is 0 to 2 above the lava surface.
    pub fn is_good_vertex_for_placing_steam(&self, i: i32) -> bool {
        let d = self.st.borrow().lava_depth[i64::from(i).wrap::<usize>()];
        if tuning().k_min_amount_for_deposit_to_happen >= d {
            return false;
        }
        let t = self.terrain();
        if !t.is_water_vertex(i) {
            return false;
        }
        let wl = t.get_water_level_by_index(i);
        let v = wl - self.st.borrow().surface[i64::from(i).wrap::<usize>()].y;
        (0.0..2.0).contains(&v)
    }

    /// Stops steam whose vertex no longer serves it (Stop(0)) and releases it. Removes released steam from the map after the loop.
    pub fn update_steam_effects(&self) {
        let keys: Vec<i32> = self.steam_effects.borrow().keys().copied().collect();
        let mut gone = Vec::new();
        for k in keys {
            let Some(vertex) = self.steam_effects.borrow().get(&k).map(|s| s.vertex) else { continue };
            if !self.is_good_vertex_for_placing_steam(vertex) {
                let eff = self.steam_effects.borrow_mut().get_mut(&k).and_then(|s| s.effect.take());
                if let Some(e) = eff {
                    e.stop(VisualEffectTransitionType(0));
                    drop(e);
                }
                gone.push(k);
            }
        }
        for k in gone {
            self.steam_effects.borrow_mut().remove(&k);
        }
    }

    /// With the gradient loaded, sweeps the padded region. Sets y = lava + terrain, places steam where it serves, colors by depth from the gradient, and sets alpha by the min/max alpha depths. Updates the lava box where lava > 0.
    pub fn prepare_for_display(&self) {
        self.update_steam_effects();
        let Some(buf) = STATICS.with(|s| s.borrow().color_gradient_buf.clone()) else { return };
        let t = tuning();
        let range = t.k_max_alpha_depth - t.k_min_alpha_depth;
        let min_alpha = t.k_min_alpha;
        let mut r = self.st.borrow().extent_rect;
        let terrain = self.terrain();
        terrain.pad_rectangle(&mut r, 1);
        let ht = STATICS.with(|s| s.borrow().s_color_gradient_buf_ht);
        let scale = f32::from(!min_alpha);
        let (mut x1, mut z1, mut x2, mut z2) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let mut z = r.y1;
        while z <= r.y2 {
            let mut x = r.x1;
            if x <= r.x2 {
                let row = self.st.borrow().vert_count_x * z;
                loop {
                    let i = i64::from(x + row).wrap::<usize>();
                    let d = self.st.borrow().lava_depth[i];
                    if d > 0.0 {
                        if x1 > x {
                            x1 = x;
                        }
                        if x2 < x {
                            x2 = x;
                        }
                        if z1 > z {
                            z1 = z;
                        }
                        if z2 < z {
                            z2 = z;
                        }
                    }
                    self.st.borrow_mut().surface[i].y = d + Self::alt(&terrain, i.wrap::<i64>());
                    if self.is_good_vertex_for_placing_steam(row + x) {
                        self.add_steam_effect(x, z);
                    }
                    let g = self.st.borrow().lava_depth[i] * t.k_lava_color_gradient_map_factor;
                    let gi = g.trunc_sat::<i32>();
                    let y = if gi < 0 { 0 } else { ht.min(gi) };
                    let c = buf.get_pixel(0, y.cast_unsigned());
                    let d2 = self.st.borrow().lava_depth[i];
                    let a = if d2 <= 0.0 {
                        0
                    } else if t.k_min_alpha_depth >= d2 {
                        min_alpha
                    } else if d2 >= t.k_max_alpha_depth {
                        255
                    } else {
                        (((d2 - t.k_min_alpha_depth) * scale / range).trunc_sat::<i32>().trunc::<u8>())
                            .wrapping_add(min_alpha)
                    };
                    self.st.borrow_mut().surface[i].color =
                        [(c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>(), a];
                    let more = x < r.x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            z += 1;
        }
        self.st.borrow_mut().extent_rect = GridRect { x1, y1: z1, x2, y2: z2 };
    }

    /// Advances the lava flow by dt. The source gains production * dt and extends the region. Each lava vertex drains to its lowest neighbor by a flow limited by half the drop, the max flow rate scaled by drop, and the lava present, and sets fire on the receiving vertex. At the map edge, lava is lost at d * 1e-7 * dt.
    /// With solidification on, lava below the minimum deposit amount falls to 90% (zero below 0.1). Otherwise it deposits min(1, rate * dt), scaled by the underwater multiple in water, adds a decal and raises the vertex.
    /// Then pads the region and prepares the display. With a deposit, redisplays the terrain and cycles texture accumulation (stop every 100 calls).
    pub fn do_lava_flow(&self, dt: u32) {
        let (prod, inited, solidification_rate, vert_count_x, source_rect) = {
            let st = self.st.borrow();
            (st.lava_production_rate, st.inited, st.solidification_rate, st.vert_count_x, st.source_rect)
        };
        // Initial dirty rectangle: minimums at i32::MAX and maximums at i32::MIN, so the first update sets it.
        let mut dirty = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };
        if inited == 0 {
            return;
        }
        let t = tuning();
        let fdt = dt.to_f32_lossy();
        let solid = solidification_rate * fdt;
        let solid_water = t.k_under_water_solidification_multiple * solid;
        let w = vert_count_x;
        // A fonte.
        let src = source_rect;
        let mut y = src.y1;
        if y <= src.y2 {
            let add = prod * fdt;
            loop {
                let mut x = self.st.borrow().source_rect.x1;
                if x <= self.st.borrow().source_rect.x2 {
                    let mut idx = i64::from(w.wrapping_mul(y).wrapping_add(x));
                    loop {
                        self.st.borrow_mut().lava_depth[idx.wrap::<usize>()] += add;
                        let mut r = self.st.borrow().extent_rect;
                        if r.x1 > x {
                            r.x1 = x;
                        }
                        if r.x2 < x {
                            r.x2 = x;
                        }
                        if r.y1 > y {
                            r.y1 = y;
                        }
                        if r.y2 < y {
                            r.y2 = y;
                        }
                        self.st.borrow_mut().extent_rect = r;
                        idx += 1;
                        let more = x < self.st.borrow().source_rect.x2;
                        x = x.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = y < self.st.borrow().source_rect.y2;
                y = y.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        let terrain = self.terrain();
        let mut y = self.st.borrow().extent_rect.y1;
        if y <= self.st.borrow().extent_rect.y2 {
            // Edge loss is 1e-7 per unit of `fdt`, with the value capped at 1.0.
            let edge_loss = 1e-7f32 * fdt;
            let land = if 1.0f32 < solid { 1.0f32 } else { solid };
            let water = if 1.0f32 < solid_water { 1.0f32 } else { solid_water };
            loop {
                let x1 = self.st.borrow().extent_rect.x1;
                if x1 <= self.st.borrow().extent_rect.x2 {
                    let base32 = w.wrapping_mul(y).wrapping_add(x1);
                    let base = i64::from(base32);
                    let mut k: i64 = 0;
                    loop {
                        let cur = (base + k).wrap::<usize>();
                        let idx = (base32.cast_unsigned()).wrapping_add(k.trunc::<u32>());
                        let d = self.st.borrow().lava_depth[cur];
                        if !(0.0f32 >= d) {
                            let vw = terrain.vert_count_x.get();
                            let q = idx / vw;
                            let rem = idx.wrapping_sub(q.wrapping_mul(vw));
                            let flow;
                            let mut to: i32 = -1;
                            let edge = rem == 0
                                || vw > idx
                                || rem.cast_signed() == terrain.cell_count_x.get()
                                || q.cast_signed() == terrain.cell_count_z.get();
                            let mut go = true;
                            if edge {
                                flow = d * edge_loss;
                            } else {
                                let n = self.get_neighbor_with_lowest_lava_level(idx.cast_signed());
                                if n < 0 {
                                    flow = 0.0;
                                    go = false;
                                } else {
                                    let j = (terrain.neighbor_offsets.get()[n.wrap::<usize>()].cast_unsigned())
                                        .wrapping_add(idx)
                                        .cast_signed();
                                    to = j;
                                    let dc = self.st.borrow().lava_depth[cur];
                                    let hc = Self::alt(&terrain, cur.wrap::<i64>()) + dc;
                                    let hj = self.st.borrow().lava_depth[i64::from(j).wrap::<usize>()]
                                        + Self::alt(&terrain, i64::from(j));
                                    let diff = (hc - hj) * 0.5f32;
                                    let mut rate = t.k_max_flow_rate;
                                    if !(diff >= t.k_ht_diff_for_max_flow_rate) {
                                        rate = rate * diff / t.k_ht_diff_for_max_flow_rate;
                                    }
                                    let m = if dc < diff { dc } else { diff };
                                    let r = rate * m * fdt;
                                    flow = if m < r { m } else { r };
                                }
                            }
                            if go && flow > 0.0 {
                                if to >= 0 {
                                    let dj = self.st.borrow().lava_depth[i64::from(to).wrap::<usize>()];
                                    self.set_things_on_fire(to, dj, flow);
                                    self.st.borrow_mut().lava_depth[i64::from(to).wrap::<usize>()] += flow;
                                }
                                self.st.borrow_mut().lava_depth[cur] -= flow;
                            }
                            if solid > 0.0 {
                                let d = self.st.borrow().lava_depth[cur];
                                if t.k_min_amount_for_deposit_to_happen > d {
                                    // Values below 0.1 drop to zero; otherwise the value decays by a factor of 0.9 each step.
                                    self.st.borrow_mut().lava_depth[cur] = if d < 0.1f32 { 0.0 } else { d * 0.9f32 };
                                } else {
                                    let x = x1.wrapping_add(k.trunc::<i32>());
                                    let f = if terrain.is_water_vertex(idx.cast_signed()) { water } else { land };
                                    let d = self.st.borrow().lava_depth[cur];
                                    let amt = f * d;
                                    self.st.borrow_mut().lava_depth[cur] = d - amt;
                                    self.add_decal(x, y);
                                    terrain.raise_vertex(idx, amt * t.k_liquid_to_solid_conversion_factor);
                                    if dirty.x1 > x {
                                        dirty.x1 = x;
                                    }
                                    if dirty.x2 < x {
                                        dirty.x2 = x;
                                    }
                                    if dirty.y1 > y {
                                        dirty.y1 = y;
                                    }
                                    if dirty.y2 < y {
                                        dirty.y2 = y;
                                    }
                                }
                            }
                        }
                        let x = x1.wrapping_add(k.trunc::<i32>());
                        k += 1;
                        if x >= self.st.borrow().extent_rect.x2 {
                            break;
                        }
                    }
                }
                let more = y < self.st.borrow().extent_rect.y2;
                y = y.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        let mut r = self.st.borrow().extent_rect;
        terrain.pad_rectangle(&mut r, 1);
        self.st.borrow_mut().extent_rect = r;
        self.prepare_for_display();
        if dirty.x1 > dirty.x2 || dirty.y1 > dirty.y2 {
            return;
        }
        terrain.redisplay_terrain_rect(true, true, &dirty, 3);
        let n = self.st.borrow().redisplay_counter;
        self.st.borrow_mut().redisplay_counter = n.wrapping_add(1);
        if n >= 99 {
            terrain.stop_accumulating_texture_updates();
            self.st.borrow_mut().redisplay_counter = 0;
        }
        terrain.start_accumulating_texture_updates();
    }

    /// Ages the decals. Those past the scorch decal lifetime fade out from 1 to 0, are released, and are removed from the map after the loop.
    pub fn tick_decals(&self, dt: u32) {
        let t = tuning();
        let keys: Vec<i32> = self.decals.borrow().keys().copied().collect();
        let mut gone = Vec::new();
        for k in keys {
            let decal = {
                let mut m = self.decals.borrow_mut();
                let Some(info) = m.get_mut(&k) else { continue };
                info.age = info.age.wrapping_add(dt);
                if info.age < t.k_scorch_decal_life_time {
                    continue;
                }
                info.decal.take()
            };
            gone.push(k);
            if let Some(d) = decal {
                d.decal.set_opacity_fade(
                    &*d,
                    t.k_scorch_decal_fade_out_time,
                    PropOccupantTerrainDecalCompletionAction(1),
                    1.0,
                    0.0,
                );
                drop(d);
            }
        }
        for k in gone {
            self.decals.borrow_mut().remove(&k);
        }
    }

    /// Advances the texture frame every animation-frame duration, runs the lava flow, burns around while there is production, and ticks the decals.
    pub fn do_animation_tick(&self, dt: u32) {
        // Read the zoom first: a borrow inside the `if let` scrutinee would live through the whole
        // block and collide with the mutable borrow below.
        let zoom = self.st.borrow().texture_zoom;
        if let Some(b) = surface_binding(zoom) {
            let frame_duration = tuning().k_animation_frame_duration;
            let mut st = self.st.borrow_mut();
            st.frame_time = st.frame_time.wrapping_add(dt);
            if st.frame_time > frame_duration {
                st.frame_time = 0;
                let f = st.frame.wrapping_add(1);
                st.frame = if f >= b.count() { 0 } else { f };
            }
        }
        self.do_lava_flow(dt);
        if self.st.borrow().lava_production_rate > 0.0 {
            self.burn_surrounding_stuff();
        }
        self.tick_decals(dt);
    }

    /// Removes the entry for this key from the steam map. Dropping the entry releases the effect's Rc.
    pub fn mark_steam_ended(&self, key: u32) {
        self.steam_effects.borrow_mut().remove(&(key.cast_signed()));
    }

    /// Shuts down after init: clears the flag, stops accumulating texture updates on the terrain, removes decals and steam effects, removes the two message notifications, removes the view object from the renderer, removes the tickable object from the ATM, and releases the fire, effects, vectors and terrain. Always returns true.
    pub fn shutdown(&self) -> bool {
        if self.st.borrow().inited == 0 {
            return true;
        }
        self.st.borrow_mut().inited = 0;
        let terrain = self.terrain.borrow().clone();
        if let Some(t) = &terrain {
            t.stop_accumulating_texture_updates();
        }
        self.remove_decals();
        self.remove_steam_effects();
        if let Some(ms2) = ms2()
            && let Some(me) = self.me.upgrade()
        {
            let target: TargetRef = me;
            SUBSCRIPTIONS.remove(&*ms2, &target);
        }
        if self.st.borrow().view_object_added != 0 {
            if let Some(renderer) = renderer() {
                let me: Option<Rc<dyn ViewObject3DInterface>> =
                    self.me.upgrade().map(|m| m as Rc<dyn ViewObject3DInterface>);
                renderer.remove_view_object(me.as_ref());
            }
            self.st.borrow_mut().view_object_added = 0;
        }
        if self.st.borrow().tickable_added != 0 {
            if let Some(atm) = atm() {
                let target: Option<TargetRef> = self.me.upgrade().map(|m| m as TargetRef);
                atm.remove_tickable_object(target.as_ref(), 192);
            }
            self.st.borrow_mut().tickable_added = 0;
        }
        *self.fire_manager.borrow_mut() = None;
        *self.effects_manager.borrow_mut() = None;
        self.st.borrow_mut().lava_depth = Vec::new();
        self.st.borrow_mut().surface = Vec::new();
        *self.terrain.borrow_mut() = None;
        true
    }

    pub fn set_lava_production_rate(&self, rate: f32) {
        self.st.borrow_mut().lava_production_rate = rate;
    }

    pub fn set_solidification_rate(&self, rate: f32) {
        self.st.borrow_mut().solidification_rate = rate;
    }

    /// For each row of the lava grid, the stretches with alpha (in that row or the one below) are drawn with the vertex buffer extension, using indexed primitives.
    pub fn draw_lava_surface_with_vert_buf_extension(&self) {
        let bytes = {
            let st = self.st.borrow();
            let mut b = Vec::with_capacity(st.surface.len() * 32);
            for v in st.surface.iter() {
                v.bytes(&mut b);
            }
            b
        };
        let idx: Rc<[u16]> = STATICS.with(|s| Rc::from(s.borrow().s_triangle_indices.as_slice()));
        vert_buf_extn::STATE.with(|s| s.borrow_mut().vertex_data = vert_buf_extn::VertexData::Bytes(Rc::from(bytes)));
        vert_buf_extn::set_index_buffer(idx, false);
        vert_buf_extn::create_buffer();
        let mut z = self.st.borrow().draw_rect.y1;
        while z < self.st.borrow().draw_rect.y2 {
            let mut x = self.st.borrow().draw_rect.x1;
            let mut start = -1;
            let next;
            if x <= self.st.borrow().draw_rect.x2 {
                let (vert_count_x, cell_count_x) = {
                    let st = self.st.borrow();
                    (st.vert_count_x, st.cell_count_x)
                };
                let row = vert_count_x * z;
                loop {
                    if self.alpha(i64::from(x + row)) == 0 && self.alpha(i64::from(row + x + vert_count_x)) == 0 {
                        if start >= 0 {
                            let end = if x >= cell_count_x { cell_count_x } else { x + 1 };
                            if end > start {
                                vert_buf_extn::draw_prims_indexed_using_vert_buf(z, start, end);
                            }
                            start = -1;
                        }
                    } else if start < 0 {
                        start = (x - 1).max(0);
                    }
                    let n = x + 1;
                    if x >= self.st.borrow().draw_rect.x2 {
                        next = n;
                        break;
                    }
                    x = n;
                }
            } else {
                next = x;
            }
            if start >= 0 {
                let end = next.min(self.st.borrow().visible_rect.x2);
                if end > start {
                    vert_buf_extn::draw_prims_indexed_using_vert_buf(z, start, end);
                }
            }
            z += 1;
        }
        vert_buf_extn::flush_buffer();
    }

    /// Draws the same stretches without the vertex buffer extension: the vertex buffer is set per row, and 6 indices per cell are drawn starting from the cell's triangle-index offset.
    pub fn draw_lava_surface_without_vert_buf_extension(&self, ctx: &dyn LavaDrawContext) {
        let tri = STATICS.with(|s| s.borrow().s_triangle_indices.clone());
        let mut first: usize = 0;
        let draw = |row: i32, cells: i32, first: usize| {
            let st = self.st.borrow();
            let w = st.vert_count_x;
            ctx.set_vertex_buffer(11, w.cast_unsigned(), &st.surface[i64::from(w * row).wrap::<usize>()..]);
            drop(st);
            ctx.draw_prims_indexed(0, (cells << 1) * 3, &tri[first.min(tri.len())..]);
        };
        let (draw_rect_y1, draw_rect_y2) = {
            let st = self.st.borrow();
            (st.draw_rect.y1, st.draw_rect.y2)
        };
        let mut z = draw_rect_y1;
        while z < draw_rect_y2 {
            let (draw_rect_x1, draw_rect_x2, vert_count_x, cell_count_x, visible_rect_x2) = {
                let st = self.st.borrow();
                (st.draw_rect.x1, st.draw_rect.x2, st.vert_count_x, st.cell_count_x, st.visible_rect.x2)
            };
            let mut x = draw_rect_x1;
            if x <= draw_rect_x2 {
                let row = vert_count_x * z;
                let mut start = -1;
                let mut next;
                loop {
                    if self.alpha(i64::from(row + x)) == 0 && self.alpha(i64::from(row + x + vert_count_x)) == 0 {
                        if start >= 0 {
                            let end = if x >= cell_count_x { cell_count_x } else { x + 1 };
                            if end > start {
                                draw(z, end - start, first);
                            }
                            start = -1;
                        }
                    } else if start < 0 {
                        start = (x - 1).max(0);
                        first = ((start << 1) * 3).cast_unsigned() as usize;
                    }
                    next = x + 1;
                    if x >= draw_rect_x2 {
                        break;
                    }
                    x = next;
                }
                if start >= 0 {
                    let end = next.min(visible_rect_x2);
                    if end > start {
                        draw(z, end - start, first);
                    }
                }
            }
            z += 1;
        }
    }

    /// Reassigns u/v when the zoom changes, binds the frame's texture, uses a white self-lit shade, draws the surface with or without the vertex buffer extension, then resets the shade.
    pub fn draw_lava_surface(&self, ctx: &dyn LavaDrawContext, vert_buf_extn: bool) {
        let mut zoom = ctx.zoom();
        if zoom != self.st.borrow().texture_zoom {
            self.assign_surface_texture_coordinates(zoom);
            zoom = ctx.zoom();
            self.st.borrow_mut().texture_zoom = zoom;
        }
        if let Some(b) = surface_binding(zoom) {
            ctx.set_texture(b.texture(self.st.borrow().frame as usize), 0);
        }
        ctx.set_self_lit_shade(&Vector3 { x: 1.0, y: 1.0, z: 1.0 });
        if vert_buf_extn {
            self.draw_lava_surface_with_vert_buf_extension();
        } else {
            self.draw_lava_surface_without_vert_buf_extension(ctx);
        }
        ctx.reset_shade();
    }

    fn draw_side(&self, start: i64, step: i64, mut n: i32, along_z: bool, ctx: &dyn LavaDrawContext) {
        let t = self.terrain();
        let mut i = start;
        while n != 0 {
            n -= 1;
            if self.alpha(i) != 0 || self.alpha(i + step) != 0 {
                let (a, b) = {
                    let st = self.st.borrow();
                    (st.surface[i.wrap::<usize>()], st.surface[(i + step).wrap::<usize>()])
                };
                let (ta, tb) = (Self::alt(&t, i), Self::alt(&t, i + step));
                let mut q = self.st.borrow().side_vertices;
                let (ua, ub) = if along_z { (a.z * K_UV, b.z * K_UV) } else { (a.x * K_UV, b.x * K_UV) };
                q[0] = SideVertex { x: a.x, y: a.y, z: a.z, color: q[0].color, u: ua, v: a.y * K_UV };
                q[1] = SideVertex { x: a.x, y: ta, z: a.z, color: q[1].color, u: ua, v: ta * K_UV };
                q[2] = SideVertex { x: b.x, y: tb, z: b.z, color: q[2].color, u: ub, v: tb * K_UV };
                q[3] = SideVertex { x: b.x, y: b.y, z: b.z, color: q[3].color, u: ub, v: b.y * K_UV };
                self.st.borrow_mut().side_vertices = q;
                ctx.draw_prims(6, 10, 4, &q);
            }
            i += step;
        }
    }

    /// On row `row`, from `from` to `to`, emits one quad per pair with alpha: lava on top, terrain below.
    pub fn draw_x_side(&self, row: i32, from: i32, to: i32, ctx: &dyn LavaDrawContext) {
        let d = to.wrapping_sub(from);
        let n = (d.wrapping_add(d >> 31)) ^ (d >> 31);
        let vert_count_x = self.st.borrow().vert_count_x;
        let start = i64::from(row * vert_count_x + from);
        self.draw_side(start, if to > from { 1 } else { -1 }, n, false, ctx);
    }

    /// Same as the X side, but on column `col`, with u taken from z.
    pub fn draw_z_side(&self, col: i32, from: i32, to: i32, ctx: &dyn LavaDrawContext) {
        let d = to.wrapping_sub(from);
        let n = (d.wrapping_add(d >> 31)) ^ (d >> 31);
        let w = self.st.borrow().vert_count_x;
        let step = if to > from { w } else { -w };
        self.draw_side(i64::from(w * from + col), i64::from(step), n, true, ctx);
    }

    /// Only drawn when the visible rectangle touches the city's edge. Sets the side texture and draws the sides that touch the edge.
    pub fn draw_sides(&self, ctx: &dyn LavaDrawContext) {
        let (r, cell_count_x, cell_count_z) = {
            let st = self.st.borrow();
            (st.draw_rect, st.cell_count_x, st.cell_count_z)
        };
        if r.y1 > 0 && r.y2 < cell_count_z && r.x1 > 0 && r.x2 < cell_count_x {
            return;
        }
        if let Some(b) = STATICS.with(|s| s.borrow().side_tex_binding.clone()) {
            ctx.set_texture(b.texture(0), 0);
        }
        if r.y1 == 0 {
            self.draw_x_side(0, r.x2, r.x1, ctx);
        }
        if r.y2 == cell_count_z {
            self.draw_x_side(r.y2, r.x1, r.x2, ctx);
        }
        if r.x1 == 0 {
            self.draw_z_side(0, r.y1, r.y2, ctx);
        }
        if r.x2 != cell_count_x {
            return;
        }
        self.draw_z_side(r.x2, r.y2, r.y1, ctx);
    }

    /// Reads the tuning values from the lava exemplar properties. The max flow rate is divided by 1,000,000.
    pub fn read_tuning_parameters() {
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x88cd_66e9, instance_id: 5 };
        let Some(h) = tuning_exemplar(&key, 0xa521_60f5) else { return };
        let mut t = tuning();
        h.get_f32(0x6998_7e60, &mut t.k_lava_color_gradient_map_factor);
        h.get_f32(0x6998_7e61, &mut t.k_max_flow_rate);
        t.k_max_flow_rate /= 1000000.0f32;
        h.get_f32(0x6998_7e62, &mut t.k_ht_diff_for_max_flow_rate);
        h.get_f32(0x6998_7e63, &mut t.k_liquid_to_solid_conversion_factor);
        h.get_u8(0x6998_7e64, &mut t.k_min_alpha);
        h.get_f32(0x6998_7e65, &mut t.k_min_alpha_depth);
        h.get_f32(0x6998_7e66, &mut t.k_max_alpha_depth);
        h.get_f32(0x6998_7e67, &mut t.k_scorched_terrain_decal_size);
        h.get_f32(0x6998_7e68, &mut t.k_under_water_solidification_multiple);
        h.get_f32(0x6998_7e69, &mut t.k_lava_height_burn_threshold);
        h.get_f32(0x6998_7e6a, &mut t.k_lava_height_deep_fry_threshold);
        h.get_u32(0x6998_7e6b, &mut t.k_animation_frame_duration);
        h.get_f32(0x6998_7e6c, &mut t.k_min_amount_for_deposit_to_happen);
        h.get_u32(0x6998_7e6d, &mut t.k_scorch_decal_life_time);
        h.get_f32(0x6998_7e6e, &mut t.k_scorch_decal_fade_in_time);
        h.get_f32(0x6998_7e6f, &mut t.k_scorch_decal_fade_out_time);
        set_tuning(t);
    }

    /// Releases the side textures, the five surface textures and the gradient. Always returns true.
    pub fn static_shutdown(_p: *mut c_void) -> bool {
        STATICS.with(|s| {
            let mut s = s.borrow_mut();
            if !s.sb_inited {
                return true;
            }
            s.sb_inited = false;
            s.side_tex_binding = None;
            for b in &mut s.surface_tex_binding {
                *b = None;
            }
            s.color_gradient_buf = None;
            true
        })
    }

    /// Runs once: reads tuning, registers the static shutdown hook with the game service, creates the colour gradient (height - 1 in the gradient buffer), loads the surface textures by zoom level, and loads the side texture.
    pub fn static_init() -> bool {
        if STATICS.with(|s| s.borrow().sb_inited) {
            return true;
        }
        STATICS.with(|s| s.borrow_mut().sb_inited = true);
        Self::read_tuning_parameters();
        if let Some(app) = ctx().try_sc4() {
            app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        }
        let mut key = PersistResourceKey { type_id: KEY_TYPE, group_id: KEY_GROUP, instance_id: 0xc990_9fb8 };
        if let Some(loaded) = load_color_gradient(&key) {
            let ht = loaded.as_ref().map(|b| b.height() - 1);
            STATICS.with(|s| {
                let mut s = s.borrow_mut();
                s.color_gradient_buf = loaded;
                if let Some(h) = ht {
                    s.s_color_gradient_buf_ht = h;
                }
            });
        }
        for i in 0..5u32 {
            key.instance_id = 0x0990_9b00 + i;
            let b = texture_binding(&key);
            STATICS.with(|s| s.borrow_mut().surface_tex_binding[i as usize] = b);
        }
        key.instance_id = 0x699c_a236;
        let b = texture_binding(&key);
        STATICS.with(|s| s.borrow_mut().side_tex_binding = b);
        true
    }

    /// For each cell c, emits six indices: [c, n+c+1, n+c+2, c, n+c+2, c+1]. The Vec grows as needed.
    pub fn init_triangle_indices(n: i32) {
        STATICS.with(|s| {
            let mut s = s.borrow_mut();
            if s.s_tri_index_cell_count_x == n {
                return;
            }
            s.s_tri_index_cell_count_x = n;
            let need = (n.max(0).wrap::<usize>()) * 6;
            if s.s_triangle_indices.len() < need {
                s.s_triangle_indices.resize(need, 0);
            }
            for c in 0..n.max(0) {
                let o = c.wrap::<usize>() * 6;
                let d = n.wrapping_add(c).wrapping_add(2).trunc::<u16>();
                s.s_triangle_indices[o] = c.trunc::<u16>();
                s.s_triangle_indices[o + 1] = n.wrapping_add(c).wrapping_add(1).trunc::<u16>();
                s.s_triangle_indices[o + 2] = d;
                s.s_triangle_indices[o + 3] = c.trunc::<u16>();
                s.s_triangle_indices[o + 4] = d;
                s.s_triangle_indices[o + 5] = (c + 1).trunc::<u16>();
            }
        });
    }

    /// Builds the grid of surface vertices: x = col * w, z = row * w, with the last two components zero and depth 0. Texture u/v follow the zoom from the view utilities, or are 0 if there are none.
    pub fn init_surface_points(&self) {
        let (w0, h) = {
            let st = self.st.borrow();
            (st.vert_count_x, st.vert_count_z)
        };
        let n = (i64::from(w0) * i64::from(h)).max(0).wrap::<usize>();
        {
            let mut st = self.st.borrow_mut();
            st.surface = vec![LavaVertex::default(); n];
            st.lava_depth = vec![0.0; n];
        }
        let mut w = w0;
        let mut row = 0;
        while row < h {
            if w > 0 {
                let fz = row.to_f32_lossy();
                let mut cw = self.st.borrow().cell_width;
                let zz = fz * cw;
                let mut col = 0;
                loop {
                    let i = (i64::from(w) * i64::from(row) + i64::from(col)).wrap::<usize>();
                    {
                        let mut st = self.st.borrow_mut();
                        st.surface[i].x = col.to_f32_lossy() * cw;
                        st.surface[i].z = zz;
                        st.surface[i].scale = 0.0;
                        st.surface[i].padding_1c = 0;
                        st.lava_depth[i] = 0.0;
                    }
                    col += 1;
                    w = self.st.borrow().vert_count_x;
                    if col >= w {
                        break;
                    }
                    cw = self.st.borrow().cell_width;
                }
            }
            row += 1;
        }
        let zoom = view_utilities_zoom();
        self.st.borrow_mut().texture_zoom = zoom;
        self.assign_surface_texture_coordinates(zoom);
    }

    /// Runs static init, sizes the city-related arrays and triangle indices, sets up the terrain (height offset and cell width), builds the surface and the effects manager, creates the fire disaster manager, registers the two message notifications, and sets the four side vertices to opaque red (0xff0000ff).
    pub fn init(&self) -> bool {
        if !STATICS.with(|s| s.borrow().sb_inited) {
            Self::static_init();
        }
        if self.st.borrow().inited != 0 {
            return true;
        }
        self.st.borrow_mut().inited = 1;
        let city = ctx().city();
        let cell_count_x = city.cell_count_x();
        let cz = city.cell_count_z();
        {
            let mut st = self.st.borrow_mut();
            st.cell_count_x = cell_count_x;
            st.cell_count_z = cz;
            st.vert_count_x = cell_count_x + 1;
            st.vert_count_z = cz + 1;
            let a = cell_count_x / 4;
            st.block_count_x = a;
            let b = cz / 4;
            st.block_count_z = b;
            st.max_block_x = a - 1;
            st.max_block_z = b - 1;
        }
        if cell_count_x != STATICS.with(|s| s.borrow().s_tri_index_cell_count_x) {
            Self::init_triangle_indices(cell_count_x);
        }
        let t = city.get_terrain().and_then(|t| concrete_terrain(&t));
        *self.terrain.borrow_mut() = t.clone();
        if let Some(t) = &t {
            self.st.borrow_mut().cell_width = terrain_cell_width(t);
        }
        self.init_surface_points();
        *self.effects_manager.borrow_mut() = city.get_effects_manager();
        if self.fire_manager.borrow().is_none() {
            let layer = city.get_disaster_layer().expect("GetDisasterLayer null");
            let mgr = layer.get_disaster_manager(0x621c_da33).expect("GetDisasterManager null");
            let fire = mgr.as_fire_manager();
            *self.fire_manager.borrow_mut() = fire;
        }
        if let Some(ms2) = ms2()
            && let Some(me) = self.me.upgrade()
        {
            let target: TargetRef = me;
            SUBSCRIPTIONS.add(&*ms2, &target);
        }
        let mut q = self.st.borrow().side_vertices;
        for v in &mut q {
            v.color = 0xff00_00ff;
        }
        self.st.borrow_mut().side_vertices = q;
        true
    }

    /// Fades each decal out from 1 to 0 and releases it. The map is left empty.
    pub fn remove_decals(&self) {
        let t = tuning();
        let keys: Vec<i32> = self.decals.borrow().keys().copied().collect();
        for k in keys {
            let d = self.decals.borrow_mut().get_mut(&k).and_then(|i| i.decal.take());
            if let Some(d) = d {
                d.decal.set_opacity_fade(
                    &*d,
                    t.k_scorch_decal_fade_out_time,
                    PropOccupantTerrainDecalCompletionAction(2),
                    1.0,
                    0.0,
                );
                drop(d);
            }
        }
        self.decals.borrow_mut().clear();
    }

    /// In map order, stops each steam effect (stop(1)) and releases it. The map is left empty.
    pub fn remove_steam_effects(&self) {
        let keys: Vec<i32> = self.steam_effects.borrow().keys().copied().collect();
        for k in keys {
            let e = self.steam_effects.borrow_mut().get_mut(&k).and_then(|s| s.effect.take());
            if let Some(e) = e {
                e.stop(VisualEffectTransitionType(1));
                drop(e);
            }
        }
        self.steam_effects.borrow_mut().clear();
    }

    /// Starts a lava flow at (x, z). The source cell is x/16 and z/16, floored. The radius in cells is the radius truncated, and the flow rectangle is built around the source vertex. Burning is reset to 0. The object is added to the renderer's view once, and if `tick` is set, it is also added to the ATM's tickables.
    pub fn start_lava_flow(&self, x: f32, z: f32, radius: f32, tick: bool) {
        let cx = sse_floor(x * 0.0625f32);
        let cz = sse_floor(z * 0.0625f32);
        let cell_width = self.st.borrow().cell_width;
        let r = cvttss2si(radius / cell_width);
        let mut rect = self.st.borrow().source_rect;
        self.terrain().create_vert_rect_around_vertex(&mut rect, cx, cz, r);
        {
            let mut st = self.st.borrow_mut();
            st.source_rect = rect;
            st.extent_rect = rect;
            st.burning = 0;
        }
        self.create_burn_around_region(cx, cz);
        if let Some(renderer) = renderer()
            && self.st.borrow().view_object_added == 0
        {
            let me: Option<Rc<dyn ViewObject3DInterface>> =
                self.me.upgrade().map(|m| m as Rc<dyn ViewObject3DInterface>);
            self.st.borrow_mut().view_object_added = u8::from(renderer.add_view_object(me.as_ref(), 5, 1000));
        }
        if !tick || self.st.borrow().tickable_added != 0 {
            return;
        }
        let Some(atm) = atm() else { return };
        let target: Option<TargetRef> = self.me.upgrade().map(|m| m as TargetRef);
        self.st.borrow_mut().tickable_added = u8::from(atm.add_tickable_object(target.as_ref(), 192));
    }

    /// If the flow rectangle is non-empty, it is intersected with the visible area and the terrain's visibility box. If anything remains, the render state is packed once, the model-view transform is reset, and the surface and sides are drawn, with or without the vertex buffer extension. Always returns true. An empty intersection zeroes the rectangle, which then does not count as empty, and drawing continues.
    pub fn update_with(&self, ctx: &dyn LavaDrawContext) -> bool {
        let ext = self.st.borrow().extent_rect;
        if ext.x1 > ext.x2 || ext.y1 > ext.y2 {
            return true;
        }
        let mut vis = self.st.borrow().visible_rect;
        self.compute_visible_rect(ctx, &mut vis);
        self.st.borrow_mut().visible_rect = vis;
        let mut r = self.st.borrow().draw_rect;
        r.intersect_rect(&ext, &vis);
        self.st.borrow_mut().draw_rect = r;
        if r.x1 > r.x2 || r.y1 > r.y2 {
            return true;
        }
        let mut bound = rect0();
        self.compute_bound_rect_based_on_terrain_visibility(ctx, &mut bound);
        let a = self.st.borrow().draw_rect;
        let mut r = a;
        r.intersect_rect(&a, &bound);
        self.st.borrow_mut().draw_rect = r;
        if r.x1 > r.x2 || r.y1 > r.y2 {
            return true;
        }
        if !STATICS.with(|s| s.borrow().sb_render_state_object_inited) {
            let mut st = PackedRenderState::default();
            st.pack_render_state(true, true, true, false, true, 1, true, 3, 4, 5, -1, -1.0, 1, -1);
            STATICS.with(|s| {
                let mut s = s.borrow_mut();
                s.s_packed_render_state = st;
                s.sb_render_state_object_inited = true;
            });
        }
        let st = STATICS.with(|s| s.borrow().s_packed_render_state);
        ctx.set_render_state(&st);
        ctx.reset_model_view_transform();
        let ext = vert_buf_extn::get_vertex_buffer_extension(&ctx.gdriver());
        self.draw_lava_surface(ctx, ext);
        self.draw_sides(ctx);
        if !ext {
            return true;
        }
        vert_buf_extn::release_vertex_buffer_extension();
        true
    }

    /// Returns the height at index z * width + x if the index is in range, otherwise 0.0. An index equal to the full length is treated as out of range and returns 0.0, rather than reading past the end of the buffer.
    pub fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        let st = self.st.borrow();
        if st.lava_depth.is_empty() {
            return 0.0;
        }
        let i = z.wrapping_mul(st.vert_count_x).wrapping_add(x);
        if i >= 0 && i <= st.vert_count_z.wrapping_mul(st.vert_count_x) {
            return st.lava_depth.get(i.wrap::<usize>()).copied().unwrap_or(0.0);
        }
        0.0
    }
}

/// Drop releases the random iterator vector and the map entries; the other fields are dropped automatically. Effects still held in the maps are released through their Rc.
impl Drop for VolcanoLava {
    fn drop(&mut self) {}
}

impl Object for VolcanoLava {
    // Interface query is implemented here. AddRef and Release come from the base class and do not change the count.
    framework::interfaces! { VolcanoLava {
        dyn MessageTarget2Interface,
        dyn Object,
    } }
}

impl MessageTarget2Interface for VolcanoLava {
    /// After init, the animation tick message calls `do_animation_tick` with data2, the steam-ended message calls `mark_steam_ended` with data1, and the shutdown message calls `shutdown`. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        if self.st.borrow().inited == 0 {
            return true;
        }
        match_msg!(msg {
            // GetData2: the elapsed milliseconds (not in the catalog's payload yet)
            msg::AnimationTick(_) => self.do_animation_tick(msg.get_data(2).trunc::<u32>()),
            msg::SteamEnded(_) => self.mark_steam_ended(msg.get_data(1).trunc::<u32>()),
            msg::CityPreShutdown(_) => {
                self.shutdown();
            }
            _ => {}
        });
        true
    }
}

impl ViewObject3DInterface for VolcanoLava {
    /// Delegates to [`VolcanoLava::update_with`] over the view [`LavaDrawContext`] of the `DrawContext`.
    fn update(&self, draw_context: &DrawContext) -> bool {
        self.update_with(draw_context)
    }
    /// Ignores its arguments and returns 0.
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

impl av_iface::VolcanoLavaInterface for VolcanoLava {
    fn shutdown(&self) -> bool {
        VolcanoLava::shutdown(self)
    }
    fn init(&self) -> bool {
        VolcanoLava::init(self)
    }
    fn set_lava_production_rate(&self, rate: f32) {
        VolcanoLava::set_lava_production_rate(self, rate);
    }
    fn set_solidification_rate(&self, rate: f32) {
        VolcanoLava::set_solidification_rate(self, rate);
    }
    fn start_lava_flow(&self, x: f32, y: f32, z: f32, is_fast: bool) {
        VolcanoLava::start_lava_flow(self, x, y, z, is_fast);
    }
    fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        VolcanoLava::get_lava_height_by_city_cell(self, x, z)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_lava_draw_context;
