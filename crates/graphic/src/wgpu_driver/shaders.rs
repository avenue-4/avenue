//! This exists only in Avenue (no original counterpart; docs/ARCHITECTURE.md "Where 1:1 applies":
//! the graphics driver below the driver interface is modern Rust): mod shader injection slots on
//! top of the fixed function shader (`shader.wgsl`), and a chain of full-screen post-processing
//! passes.
//!
//! Unlike the original game, this is opt-in only: with no mod shaders installed (the base
//! [`ShaderSet`]) the renderer uses `shader.wgsl` verbatim and runs no post pass, so the pixels are
//! the original driver's. Mod shaders and post passes never reach a readback scope
//! (`Renderer::begin_readback_scale1`): region thumbnails, snapshots and automated tests read the
//! base pipeline's pixels.
//!
//! A mod supplies plain WGSL functions for any of these slots:
//!
//! - [`ShaderSlot::Lighting`]: `fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32>`, called
//!   on the texture-environment result before fog (default: identity).
//! - [`ShaderSlot::Fog`]: `fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32>`, called instead of
//!   GL linear fog where the draw has fog on (default: the GL linear fog).
//! - [`ShaderSlot::Shadow`]: `fn avenue_shadow(c: vec4<f32>, s: ShadeIn) -> vec4<f32>`, called
//!   after `avenue_shade`, before fog (default: identity).
//! - [`ShaderSlot::Post`]: `fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame)
//!   -> vec4<f32>`, one full-screen pass each, in order, reading the colour and depth targets.
//!
//! The scene slots can also call `avenue_draw_class()` (the draw's [`DrawClass`] id),
//! `avenue_world_pos()` (the fragment in world space, through `Frame.inv_view`),
//! `avenue_model_origin()`, `avenue_model_top()`, `avenue_model_radius()` and
//! `avenue_flora_card(world_pos, foot, top, radius)` (where a flora fragment stands on the card that
//! casts its shadow), `avenue_light_dir()`, `avenue_view_dir()` and
//! `avenue_sample_shadow(world_pos)`: a 3x3 PCF lookup in the directional shadow map, 1.0 (lit)
//! while no shadow pass is active. The shadow map ([`SHADOW_MAP_SIZE`]² `Depth32Float`) exists only
//! while a Lighting or Shadow slot is installed, and is drawn only after the host gave a light
//! matrix (`Renderer::set_shadow_light_vp`): vanilla and deterministic play never make it.
//!
//! A post pass can also read neighbouring pixels through `avenue_sample_color(uv)`,
//! `avenue_sample_depth(uv)` and `avenue_texel_size()`; [`CAS_SHARPEN_POST_WGSL`] is a built-in
//! sharpening pass built on them.
//!
//! Every slot can read `frame` (the [`FrameBlock`], `@group(2) @binding(0)` in the scene shader,
//! `@group(0) @binding(3)` in a post pass). The composed WGSL is parsed, validated and reflected
//! with naga before any GPU object is made; a mod may not declare resource bindings, entry points
//! or pipeline overrides of its own.

use std::sync::Arc;

use framework::cast::*;

/// The fixed-function shader the base set uses verbatim.
pub const BASE_SCENE_WGSL: &str = include_str!("shader.wgsl");

/// Where a piece of mod WGSL goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderSlot {
    /// `avenue_shade`, after the texture environment, before fog.
    Lighting,
    /// `avenue_fog`, replacing GL linear fog.
    Fog,
    /// Reserved (no hook in the fixed-function shader yet); a source given for it is rejected.
    Water,
    /// Reserved, as [`ShaderSlot::Water`].
    Sky,
    /// `avenue_shadow`, after `avenue_shade`, before fog; installing it (or [`ShaderSlot::Lighting`])
    /// makes the shadow map.
    Shadow,
    /// The n-th full-screen post-processing pass (`avenue_post`).
    Post(u8),
}

/// Exists only in Avenue (mod shaders): what kind of geometry a draw is, tagged by the front end
/// (`WgpuDriver::set_draw_class`) and carried in each draw's state block (`Uniforms.alpha.w` of
/// `shader.wgsl`, a spare word). The base shader never reads it, so it changes no pixel; mod
/// shaders read it with `avenue_draw_class()`, and the shadow pass ([`Self::casts_shadow`]) picks
/// its casters by it.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DrawClass {
    #[default]
    Unknown = 0,
    Terrain = 1,
    Building = 2,
    Prop = 3,
    Water = 4,
    Cloud = 5,
    Ui = 6,
    /// The game's own shadows: the flat shapes it lays on the terrain under buildings and props.
    GameShadow = 7,
    /// What moves and is drawn every frame (vehicles, pedestrians, animated models).
    Dynamic = 8,
    /// Trees, on lots or planted, alone or a few side by side: a picture of the plant laid on the camera-facing
    /// half of a box. Its shadow comes from that picture stood up as a card at the model's foot, turned to the sun.
    Flora = 9,
    /// Low plants spread over the ground (scrub, flower beds): a picture laid on a wide, low box, whose shadow is
    /// cast from the box as it lies.
    GroundCover = 10,
}

impl DrawClass {
    /// The value `avenue_draw_class()` answers.
    pub fn id(self) -> u32 {
        u32::from(self as u8)
    }

    /// Whether a draw of this class goes into the shadow map (with depth test and write on).
    pub fn casts_shadow(self) -> bool {
        matches!(self, Self::Terrain | Self::Building | Self::Prop | Self::Flora | Self::GroundCover)
    }

    /// The class of a plant's model from its box (width, height, depth in metres): a plant at least half as tall
    /// as its box is wide is [`Self::Flora`], a lower one [`Self::GroundCover`].
    pub fn of_plant(size: [f32; 3]) -> DrawClass {
        let [w, h, d] = size;
        if h > 0.0 && h >= 0.5 * w.max(d) { Self::Flora } else { Self::GroundCover }
    }
}

/// The per-frame values every mod shader can read (`Frame` in WGSL), written once per frame by
/// the host ([`super::render::Renderer::set_frame_block`]). The renderer fills `resolution` itself
/// with the target being drawn: (width, height, 1 / width, 1 / height).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FrameBlock {
    pub view: [[f32; 4]; 4],
    pub inv_view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub inv_proj: [[f32; 4]; 4],
    pub sun_dir_view: [f32; 4],
    pub sun_color: [f32; 4],
    pub ambient: [f32; 4],
    /// (time of day, night factor, seconds, 0).
    pub time: [f32; 4],
    pub fog: [f32; 4],
    pub resolution: [f32; 4],
    /// Mod-controlled shader parameters.
    pub params: [[f32; 4]; 16],
    /// Reserved, always zero (`reserved0` in WGSL). It keeps the published layout of the block (Mod API 1.0):
    /// a mod shader written against it reads every member at the same offset.
    pub _reserved_horizon: [[f32; 4]; 6],
}

const IDENTITY: [[f32; 4]; 4] =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

impl Default for FrameBlock {
    /// Identity matrices, everything else zero.
    fn default() -> Self {
        Self { view: IDENTITY, inv_view: IDENTITY, proj: IDENTITY, inv_proj: IDENTITY, ..bytemuck::Zeroable::zeroed() }
    }
}

/// Size of [`FrameBlock`] (and of `Frame` in WGSL, whose members are all 16-byte aligned).
pub const FRAME_BLOCK_SIZE: u64 = std::mem::size_of::<FrameBlock>() as u64;
const _: () = assert!(FRAME_BLOCK_SIZE == 704);

/// A mod shader rejected by naga, by the binding reflection, or by wgpu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderError {
    /// The slot whose source holds the error; None when it is outside every mod source (the host
    /// glue, a missing slot function, or a wgpu error).
    pub slot: Option<ShaderSlot>,
    pub message: String,
    /// 1-based line and column (bytes) in the slot's own source; 0 when unknown.
    pub line: u32,
    pub column: u32,
}

impl ShaderError {
    fn host(message: impl Into<String>) -> Self {
        Self { slot: None, message: message.into(), line: 0, column: 0 }
    }
}

impl std::fmt::Display for ShaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.slot {
            Some(s) => write!(f, "{s:?}:{}:{}: {}", self.line, self.column, self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for ShaderError {}

/// The WGSL a mod asks for, per slot (`install_mod_shaders`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModShaderSpec {
    pub lighting: Option<String>,
    pub fog: Option<String>,
    pub water: Option<String>,
    pub sky: Option<String>,
    pub shadow: Option<String>,
    pub post: Vec<String>,
}

impl ModShaderSpec {
    /// No slot filled: the base set.
    pub fn is_empty(&self) -> bool {
        self.lighting.is_none()
            && self.fog.is_none()
            && self.water.is_none()
            && self.sky.is_none()
            && self.shadow.is_none()
            && self.post.is_empty()
    }
}

/// Side of the directional shadow map (`Depth32Float`, 64 MiB), made only for a mod with a
/// Lighting or Shadow slot.
pub const SHADOW_MAP_SIZE: u32 = 4096;
/// Depth bias of the shadow lookup (light NDC depth), against self-shadowing acne.
const SHADOW_LOOKUP_BIAS: f32 = 0.002;

/// The shadow pass's values (`AvenueShadow` in WGSL): the light's view-projection (world to wgpu
/// clip space, z in 0..w), the camera's inverse view (eye to world, `FrameBlock::inv_view`), and
/// (active, 1 / map size, lookup bias, 0).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowBlock {
    light_vp: [[f32; 4]; 4],
    inv_view: [[f32; 4]; 4],
    info: [f32; 4],
}

const SHADOW_BLOCK_SIZE: u64 = std::mem::size_of::<ShadowBlock>() as u64;

/// `ShadowBlock` in WGSL.
const SHADOW_STRUCT: &str = "struct AvenueShadow {
    light_vp: mat4x4<f32>,
    inv_view: mat4x4<f32>,
    // x: active, y: 1 / map size, z: lookup bias
    info: vec4<f32>,
};
";

/// The shadow casters' depth-only pass: `shader.wgsl` whole, with a vertex stage that takes each
/// vertex through its draw's modelview, the camera's inverse view and the light's
/// view-projection, and a fragment stage that runs the draw's texturing and alpha test only to
/// drop the fragments the scene would drop (a tree's cut-out leaves cast their own shape).
/// Buildings and props cast from their hull slid back along the camera's view by the margin
/// their picture leaves around itself, so their shadows start at the drawn walls' foot.
const CASTER_TAIL: &str = "
@group(2) @binding(0) var<uniform> avenue_shadow_block: AvenueShadow;

@vertex
fn vs_shadow(v: VsIn) -> VsOut {
    var o: VsOut;
    let di = v.draw;
    o.draw = di;
    let eye = eye_of(di, v.pos);
    var world = (avenue_shadow_block.inv_view * eye).xyz;
    let kind = u32(draws[di].alpha.w);
    var casts = 1.0;
    if (kind == 9u) {
        let foot = avenue_origin_of(di);
        let top = avenue_flora_top_of(di);
        let view = avenue_view_dir();
        let view_flat = normalize(vec3<f32>(view.x, 0.0, view.z));
        let h = world.y - foot.y + view.y * (dot(foot - world, view_flat) / max(dot(view, view_flat), 1e-3));
        casts = avenue_flora_casts(h, top);
        world = avenue_flora_card(world, foot, top, avenue_flora_radius_of(di));
    } else if (kind == 10u) {
        world = avenue_cover_spot(world, avenue_origin_of(di));
    } else if (kind == 2u || kind == 3u) {
        world = avenue_behind_margin(world, avenue_view_dir());
    }
    o.clip = avenue_shadow_block.light_vp * vec4<f32>(world, 1.0);
    let c = lit(di, v.color);
    o.color = c;
    o.flat_color = c;
    o.tc0 = draws[di].units[0].matrix * coord(draws[di].units[0].cfg.y, v);
    o.tc1 = draws[di].units[1].matrix * coord(draws[di].units[1].cfg.y, v);
    // The shadow pass draws no fog: the fog's slot carries whether a plant's point casts (see fs_shadow).
    o.fog_c = casts;
    return o;
}

@fragment
fn fs_shadow(in: VsOut) {
    // Every texture read comes before the one discard, in uniform control flow: an early discard ahead of an
    // implicit-derivative sample removes the device on older WARP builds (Windows Server 2022).
    let di = in.draw;
    var prim = in.color;
    if (draws[di].flags.z != 0u) {
        prim = in.flat_color;
    }
    let t0 = textureSample(tex0, samp0, in.tc0.xy / in.tc0.w);
    let t1 = textureSample(tex1, samp1, in.tc1.xy / in.tc1.w);
    var c = prim;
    if (draws[di].units[0].cfg.x != 0u) {
        c = apply_unit(di, 0u, t0, prim, c);
    }
    if (draws[di].units[1].cfg.x != 0u) {
        c = apply_unit(di, 1u, t1, prim, c);
    }
    let crown = avenue_crown_covers(di, in.tc0.xy / in.tc0.w, prim.a);
    let cut = draws[di].alpha.y != 0.0 && !alpha_pass(di, c.a) && (u32(draws[di].alpha.w) != 9u || !crown);
    if (in.fog_c < 0.0 || cut) {
        discard;
    }
}

// A building's or prop's picture is laid on a hull a little larger than what it shows, so the drawn walls stand
// inside the hull and their foot sits this many metres up the hull's walls, over a transparent margin.
const AVENUE_MODEL_MARGIN: f32 = 1.5;

// Where a building or prop point casts from: slid along the camera's view until it has dropped by the margin.
// The camera sees the picture just as before, but the hull's walls now meet the ground where the drawn walls do,
// so a shadow starts at the drawn foot instead of past the margin. The margin
// itself, and the picture's lowest band of yard and bushes, end up below the ground and cast nothing: seen by a
// low sun, their speckled edges would cast a comb of streaks. A camera looking (nearly) level casts from the hull
// as it is.
fn avenue_behind_margin(world_pos: vec3<f32>, view: vec3<f32>) -> vec3<f32> {
    if (view.y > -0.2) {
        return world_pos;
    }
    return world_pos + view * (AVENUE_MODEL_MARGIN / -view.y);
}

// A tree's crown casts as one mass: a gap of a texel or two between its leaves in the picture lets no light
// through, or a low sun would stretch every gap into a long streak.
fn avenue_crown_covers(di: u32, uv: vec2<f32>, alpha: f32) -> bool {
    let step = 1.5 / vec2<f32>(textureDimensions(tex0));
    let dx = vec2<f32>(step.x, 0.0);
    let dy = vec2<f32>(0.0, step.y);
    let a = max(
        max(textureSample(tex0, samp0, uv + dx).a, textureSample(tex0, samp0, uv - dx).a),
        max(textureSample(tex0, samp0, uv + dy).a, textureSample(tex0, samp0, uv - dy).a),
    );
    return alpha_pass(di, a * alpha);
}
";

/// Where a flora draw ([`DrawClass::Flora`]) casts and receives its shadow, shared by the casters'
/// module and the scene slots. A plant is a picture laid on the camera-facing half of a box, so
/// its leaves sit on the box's walls and lid, far from the trunk; the light must see the picture
/// standing upright at the plant's foot instead, as a card turned to face it.
const FLORA_CARD_WGSL: &str = "
// The direction the directional light travels, in world space (the light matrix's depth row).
fn avenue_light_dir() -> vec3<f32> {
    let vp = avenue_shadow_block.light_vp;
    let d = vec3<f32>(vp[0].z, vp[1].z, vp[2].z);
    return d / max(length(d), 1e-12);
}

// The camera's viewing direction, in world space.
fn avenue_view_dir() -> vec3<f32> {
    return normalize((avenue_shadow_block.inv_view * vec4<f32>(0.0, 0.0, -1.0, 0.0)).xyz);
}

// Draw di's model origin in world space: for a flora draw, the plant's foot.
fn avenue_origin_of(di: u32) -> vec3<f32> {
    return (avenue_shadow_block.inv_view * eye_of(di, vec3<f32>(0.0))).xyz;
}

// Draw di's flora model height above its foot, in metres: the top of the plant's crown (the renderer measures it;
// see render.rs flora_model_box).
fn avenue_flora_top_of(di: u32) -> f32 {
    let top = (avenue_shadow_block.inv_view * eye_of(di, vec3<f32>(0.0, draws[di].fog.w, 0.0))).xyz;
    return top.y - avenue_origin_of(di).y;
}

// Draw di's flora model radius, in metres: half the width of the plant's crown (the renderer measures it; see
// render.rs flora_model_box).
fn avenue_flora_radius_of(di: u32) -> f32 {
    let side = (avenue_shadow_block.inv_view * eye_of(di, vec3<f32>(draws[di].units[0].scale.z, 0.0, 0.0))).xyz;
    return length(side - avenue_origin_of(di));
}

// The middle of a plant's crown, as a share of its picture's height: below it hangs the lower half of the crown
// and then the trunk.
const AVENUE_CROWN_MIDDLE: f32 = 0.6;

// A point of a flora picture (world_pos, on its box) moved onto its shadow card; `top` is the picture's top above
// the foot (avenue_flora_top_of) and `radius` half the crown's width (avenue_flora_radius_of). The point slides
// along the camera's line of sight, which keeps it where the camera sees it, onto the upright plane through the foot
// that faces the camera: the picture as a flat cut-out with its trunk on the foot. The cut-out then turns to face
// the light square on, about the middle of the crown: about its vertical axis, so the shadow keeps the plant's full
// width whatever the hour, and back from the sun as it climbs, so a high sun sees the crown from above and its
// shadow is a crown about the trunk instead of a thin line. Its height is squashed as the sun climbs so that the
// shadow is a round crown's: as long as an upright oval crown, `radius` wide and as tall as the top part of the
// picture, would cast; as wide as it is long under a sun straight above.
fn avenue_flora_card(world_pos: vec3<f32>, foot: vec3<f32>, top: f32, radius: f32) -> vec3<f32> {
    let view = avenue_view_dir();
    let view_flat = normalize(vec3<f32>(view.x, 0.0, view.z));
    let across = vec3<f32>(-view_flat.z, 0.0, view_flat.x);
    let on_plane = world_pos + view * (dot(foot - world_pos, view_flat) / max(dot(view, view_flat), 1e-3));
    let light = avenue_light_dir();
    var light_flat = vec3<f32>(light.x, 0.0, light.z);
    if (dot(light_flat, light_flat) < 1e-6) {
        light_flat = view_flat;
    }
    light_flat = normalize(light_flat);
    var turned = vec3<f32>(-light_flat.z, 0.0, light_flat.x);
    if (dot(turned, across) < 0.0) {
        turned = -turned;
    }
    // Up the card: square to the light, leaning away from the sun by its elevation.
    let rise = clamp(-light.y, 0.0, 1.0);
    let up = vec3<f32>(0.0, sqrt(1.0 - rise * rise), 0.0) + light_flat * rise;
    let middle = AVENUE_CROWN_MIDDLE * top;
    // The oval's half height and the share of it its shadow keeps along the light: sqrt((r sin e)^2 + (b cos e)^2)
    // over b, so that the card, square to the light, casts the oval's length.
    let half = max(top - middle, 1e-3);
    let squash = length(vec2<f32>(radius * rise, half * sqrt(1.0 - rise * rise))) / half;
    let along = turned * dot(on_plane - foot, across);
    return foot + vec3<f32>(0.0, middle, 0.0) + along + up * (squash * (on_plane.y - foot.y - middle));
}

// How far above the lowest point of a flora picture that casts a shadow a point at height `h` on it is (negative:
// it casts none). The card turns about the middle of the crown, so with a high sun the trunk below would cast on the
// sun's side of the foot: what lies below the crown and would land on that side casts nothing, and the crown's
// shadow stands on the trunk's.
fn avenue_flora_casts(h: f32, top: f32) -> f32 {
    let middle = AVENUE_CROWN_MIDDLE * top;
    let rise = clamp(-avenue_light_dir().y, 0.0, 1.0);
    // Below middle * (1 - cos(elevation)) a point's shadow lands on the sun's side of the foot; below
    // 2 * middle - top is the trunk.
    let sun_side = middle * (1.0 - sqrt(1.0 - rise * rise));
    return h - min(sun_side, 2.0 * middle - top);
}

// How high above the ground, in metres, ground cover casts and receives its shadow, and how far at most that shadow
// reaches past what it covers.
const AVENUE_COVER_HEIGHT: f32 = 0.8;
const AVENUE_COVER_REACH: f32 = 1.0;

// Where a point of a ground cover picture (world_pos, on its box) casts its shadow and asks for one. Low plants
// spread over the ground are painted on the lid of a wide, shallow box, so a bush stands as high as the lid: a high
// sun would drop its shadow far below it on the screen, a low one metres away. The point slides along the camera's
// line of sight, which keeps it where the camera sees it, down to where the bush really is, just above the ground:
// AVENUE_COVER_HEIGHT up, and lower still for a low sun, so the shadow reaches only AVENUE_COVER_REACH past it;
// never higher than the box put it.
fn avenue_cover_spot(world_pos: vec3<f32>, foot: vec3<f32>) -> vec3<f32> {
    let view = avenue_view_dir();
    let light = avenue_light_dir();
    let height = world_pos.y - foot.y;
    let rise = -light.y / max(length(vec2<f32>(light.x, light.z)), 1e-3);
    let drop = height - min(height, min(AVENUE_COVER_HEIGHT, AVENUE_COVER_REACH * max(rise, 0.0)));
    if (view.y > -0.2 || drop <= 0.0) {
        return world_pos;
    }
    return world_pos + view * (drop / -view.y);
}
";

/// The `Frame` struct of [`FrameBlock`] in WGSL.
const FRAME_STRUCT: &str = "struct Frame {
    view: mat4x4<f32>,
    inv_view: mat4x4<f32>,
    proj: mat4x4<f32>,
    inv_proj: mat4x4<f32>,
    sun_dir_view: vec4<f32>,
    sun_color: vec4<f32>,
    ambient: vec4<f32>,
    time: vec4<f32>,
    fog: vec4<f32>,
    resolution: vec4<f32>,
    params: array<vec4<f32>, 16>,
    reserved0: array<vec4<f32>, 6>,
};
";

/// What the scene slots see of the fragment, and the frame block's binding.
const SCENE_PRELUDE: &str = "
// ---- Mod shader interface (wgpu_driver/shaders.rs) ----
@group(2) @binding(0) var<uniform> frame: Frame;
@group(2) @binding(1) var avenue_shadow_map: texture_depth_2d;
@group(2) @binding(2) var avenue_shadow_samp: sampler_comparison;
@group(2) @binding(3) var<uniform> avenue_shadow_block: AvenueShadow;

// The fragment being shaded: its draw's block and eye-space position (set by fs_main).
var<private> avenue_di: u32;
var<private> avenue_eye: vec3<f32>;

// The draw's DrawClass: 0 unknown, 1 terrain, 2 building, 3 prop, 4 water, 5 cloud, 6 UI,
// 7 the game's own flat shadows, 8 dynamic (vehicles and other moving models), 9 flora (trees),
// 10 ground cover (low plants spread over the ground).
fn avenue_draw_class() -> u32 {
    return u32(draws[avenue_di].alpha.w);
}

// The draw's model origin in world space; for a plant (class 9 or 10), its foot. With
// avenue_flora_card(world_pos, foot, avenue_model_top()) a tree fragment finds its place on the card
// that casts its shadow, and with avenue_cover_spot(world_pos, foot) a ground cover fragment its
// place just above the ground.
fn avenue_model_origin() -> vec3<f32> {
    return avenue_origin_of(avenue_di);
}

// For a tree (class 9), the top of its picture above its foot, in metres, as its shadow card has it.
fn avenue_model_top() -> f32 {
    return avenue_flora_top_of(avenue_di);
}

fn avenue_model_radius() -> f32 {
    return avenue_flora_radius_of(avenue_di);
}

// The fragment in world space (Frame.inv_view applied to its eye-space position).
fn avenue_world_pos() -> vec3<f32> {
    return (avenue_shadow_block.inv_view * vec4<f32>(avenue_eye, 1.0)).xyz;
}

// Directional shadow at world_pos: 3x3 PCF in the shadow map, 1.0 lit .. 0.0 shadowed; 1.0
// while no shadow pass is active or outside the light's frustum.
fn avenue_sample_shadow(world_pos: vec3<f32>) -> f32 {
    if (avenue_shadow_block.info.x == 0.0) {
        return 1.0;
    }
    let p = avenue_shadow_block.light_vp * vec4<f32>(world_pos, 1.0);
    if (p.w <= 0.0) {
        return 1.0;
    }
    let n = p.xyz / p.w;
    let uv = vec2<f32>(n.x * 0.5 + 0.5, 0.5 - n.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || n.z < 0.0 || n.z > 1.0) {
        return 1.0;
    }
    let texel = avenue_shadow_block.info.y;
    let depth_ref = n.z - avenue_shadow_block.info.z;
    var lit = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let o = vec2<f32>(f32(x), f32(y)) * texel;
            lit = lit + textureSampleCompareLevel(avenue_shadow_map, avenue_shadow_samp, uv + o, depth_ref);
        }
    }
    return lit / 9.0;
}

struct ShadeIn {
    // Window position of the fragment (@builtin(position)).
    frag_coord: vec4<f32>,
    // Primary colour (smooth or flat).
    prim: vec4<f32>,
    fog_color: vec4<f32>,
    // x: start, y: end, z: density
    fog_params: vec4<f32>,
    // Eye-space distance GL fog uses.
    eye_dist: f32,
    // GL_LINEAR fog factor (1: no fog).
    fog_factor: f32,
    // Fog enabled for the draw.
    fog_on: u32,
    // Index of the draw's state block.
    draw: u32,
};
";

const DEFAULT_SHADE: &str = "
fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return base;
}
";

const DEFAULT_SHADOW: &str = "
fn avenue_shadow(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return c;
}
";

const DEFAULT_FOG: &str = "
fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(mix(s.fog_color.rgb, c.rgb, s.fog_factor), c.a);
}
";

/// The fog block of `shader.wgsl`'s `fs_main` the scene slots replace (exactly once).
const FOG_ANCHOR: &str = "    if (draws[di].flags.w != 0u) {
        // GL_LINEAR fog (the only mode the shim sets).
        let f = clamp((draws[di].fog.y - in.fog_c) / (draws[di].fog.y - draws[di].fog.x), 0.0, 1.0);
        c = vec4<f32>(mix(draws[di].fog_color.rgb, c.rgb, f), c.a);
    }
";

const FOG_HOOK: &str = "    avenue_di = di;
    avenue_eye = in.avenue_eye;
    let avenue_in = ShadeIn(
        in.clip,
        prim,
        draws[di].fog_color,
        draws[di].fog,
        in.fog_c,
        clamp((draws[di].fog.y - in.fog_c) / (draws[di].fog.y - draws[di].fog.x), 0.0, 1.0),
        draws[di].flags.w,
        di,
    );
    c = avenue_shade(c, avenue_in);
    c = avenue_shadow(c, avenue_in);
    if (draws[di].flags.w != 0u) {
        c = avenue_fog(c, avenue_in);
    }
";

/// `shader.wgsl`'s vertex output and where its eye position is known: the composed scene shader
/// adds the eye-space position (`avenue_world_pos`) after them (each exactly once).
const VSOUT_ANCHOR: &str = "    @location(5) @interpolate(flat) draw: u32,\n";
const VSOUT_HOOK: &str = "    @location(6) avenue_eye: vec3<f32>,\n";
const VS_EYE_ANCHOR: &str = "    o.fog_c = abs(eye.z);\n";
const VS_EYE_HOOK: &str = "    o.avenue_eye = eye.xyz;\n";

/// A post pass: a full-screen triangle sampling the colour and depth targets.
const POST_PRELUDE: &str = "
@group(0) @binding(0) var post_color: texture_2d<f32>;
@group(0) @binding(1) var post_depth: texture_depth_2d;
@group(0) @binding(2) var post_samp: sampler;
@group(0) @binding(3) var<uniform> frame: Frame;

struct PostOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_post(@builtin(vertex_index) i: u32) -> PostOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: PostOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

// Neighbour sampling for post passes (sharpening, bloom, SSAO, blur): the colour target with
// the pass's linear sampler (a uv on a texel centre reads that texel exactly), the depth target at
// the nearest texel (depth is not filterable), and the size of one texel in uv.
fn avenue_texel_size() -> vec2<f32> {
    return 1.0 / vec2<f32>(textureDimensions(post_color));
}

fn avenue_sample_color(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(post_color, post_samp, uv, 0.0);
}

fn avenue_sample_depth(uv: vec2<f32>) -> f32 {
    let dims = vec2<f32>(textureDimensions(post_depth));
    let px = vec2<i32>(clamp(floor(uv * dims), vec2<f32>(0.0), dims - 1.0));
    return textureLoad(post_depth, px, 0);
}

@fragment
fn fs_post(in: PostOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(post_color));
    let px = vec2<i32>(clamp(floor(in.uv * dims), vec2<f32>(0.0), dims - 1.0));
    let color = textureLoad(post_color, px, 0);
    let depth = textureLoad(post_depth, px, 0);
    return avenue_post(in.uv, color, depth, frame);
}
";

/// Built-in [`ShaderSlot::Post`] preset: contrast adaptive sharpening on the cross of four
/// neighbours, strength `clamp(params[0].x, 0, 1)` (0: the input unchanged). Per channel, the
/// sharpening weight shrinks where the local range already reaches 0 or 1, so edges gain contrast
/// without clipping or ringing. Exists only in Avenue (visual quality; no original counterpart).
pub const CAS_SHARPEN_POST_WGSL: &str =
    "fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32> {
    let strength = clamp(f.params[0].x, 0.0, 1.0);
    if (strength <= 0.0) {
        return color;
    }
    let t = avenue_texel_size();
    let c = color.rgb;
    let n = avenue_sample_color(uv + vec2<f32>(0.0, -t.y)).rgb;
    let w = avenue_sample_color(uv + vec2<f32>(-t.x, 0.0)).rgb;
    let e = avenue_sample_color(uv + vec2<f32>(t.x, 0.0)).rgb;
    let s = avenue_sample_color(uv + vec2<f32>(0.0, t.y)).rgb;
    let lo = min(c, min(min(n, w), min(e, s)));
    let hi = max(c, max(max(n, w), max(e, s)));
    let amp = sqrt(clamp(min(lo, vec3<f32>(1.0) - hi) / max(hi, vec3<f32>(1.0e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
    let k = -amp / mix(8.0, 5.0, strength);
    let sharp = (c + (n + w + e + s) * k) / (vec3<f32>(1.0) + 4.0 * k);
    return vec4<f32>(clamp(sharp, vec3<f32>(0.0), vec3<f32>(1.0)), color.a);
}";

/// Resource bindings the composed scene module may declare: (name, group, binding).
const SCENE_BINDINGS: &[(&str, u32, u32)] = &[
    ("draws", 0, 0),
    ("camera_override", 0, 1),
    ("tex0", 1, 0),
    ("samp0", 1, 1),
    ("tex1", 1, 2),
    ("samp1", 1, 3),
    ("frame", 2, 0),
    ("avenue_shadow_map", 2, 1),
    ("avenue_shadow_samp", 2, 2),
    ("avenue_shadow_block", 2, 3),
];
const SCENE_ENTRIES: &[&str] = &["vs_main", "fs_main"];
const POST_BINDINGS: &[(&str, u32, u32)] =
    &[("post_color", 0, 0), ("post_depth", 0, 1), ("post_samp", 0, 2), ("frame", 0, 3)];
const POST_ENTRIES: &[&str] = &["vs_post", "fs_post"];

/// One mod source inside a composed module: its slot and byte range.
struct Piece {
    slot: ShaderSlot,
    range: std::ops::Range<usize>,
}

/// A composed WGSL module and where each mod source sits in it.
struct Composed {
    source: String,
    pieces: Vec<Piece>,
}

impl Composed {
    fn new(head: &str) -> Self {
        Self { source: head.to_owned(), pieces: Vec::new() }
    }

    fn host(&mut self, s: &str) {
        self.source.push_str(s);
    }

    /// Appends a mod source on lines of its own, so its line and column map back unchanged.
    fn piece(&mut self, slot: ShaderSlot, s: &str) {
        if !self.source.ends_with('\n') {
            self.source.push('\n');
        }
        let start = self.source.len();
        self.source.push_str(s);
        self.pieces.push(Piece { slot, range: start..self.source.len() });
        self.source.push('\n');
    }

    /// An error at `loc` (None: no span) as a [`ShaderError`] in its slot's coordinates.
    fn error(&self, message: String, loc: Option<naga::SourceLocation>) -> ShaderError {
        let Some(loc) = loc else { return ShaderError::host(message) };
        let at = loc.offset as usize;
        for p in &self.pieces {
            // A span at the very end of a source (an unexpected end of input) is still its own.
            if p.range.contains(&at) || at == p.range.end {
                let before = &self.source[p.range.start..at];
                let line = before.matches('\n').count() + 1;
                let column = at - before.rfind('\n').map_or(0, |n| n + 1) - p.range.start + 1;
                return ShaderError {
                    slot: Some(p.slot),
                    message,
                    line: u32::try_from(line).unwrap_or(u32::MAX),
                    column: u32::try_from(column).unwrap_or(u32::MAX),
                };
            }
        }
        ShaderError {
            message: format!("{message} (in the host glue at line {})", loc.line_number),
            ..ShaderError::host(String::new())
        }
    }

    /// Parses, validates and reflects the module: only `bindings` and `entries` may exist.
    fn check(&self, bindings: &[(&str, u32, u32)], entries: &[&str]) -> Result<(), ShaderError> {
        let module = naga::front::wgsl::parse_str(&self.source)
            .map_err(|e| self.error(e.message().to_owned(), e.location(&self.source)))?;
        for (h, var) in module.global_variables.iter() {
            let Some(rb) = &var.binding else { continue };
            let name = var.name.as_deref().unwrap_or("");
            if !bindings.iter().any(|&(n, g, b)| n == name && g == rb.group && b == rb.binding) {
                let loc = module.global_variables.get_span(h).location(&self.source);
                return Err(self.error(
                    format!(
                        "binding `{name}` at @group({}) @binding({}) is not allowed: mod shaders may not declare resources",
                        rb.group, rb.binding
                    ),
                    Some(loc),
                ));
            }
        }
        if let Some(ep) = module.entry_points.iter().find(|ep| !entries.contains(&ep.name.as_str())) {
            return Err(self.error(format!("entry point `{}` is not allowed in a mod shader", ep.name), None));
        }
        if let Some((h, o)) = module.overrides.iter().next() {
            let loc = module.overrides.get_span(h).location(&self.source);
            let name = o.name.as_deref().unwrap_or("");
            return Err(self.error(format!("pipeline override `{name}` is not allowed in a mod shader"), Some(loc)));
        }
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .map_err(|e| self.error(e.to_string(), e.location(&self.source)))?;
        Ok(())
    }
}

/// Fails when `src` does not define `fn name`.
fn require_fn(slot: ShaderSlot, src: &str, name: &str, signature: &str) -> Result<(), ShaderError> {
    let defined = src.match_indices(name).any(|(i, _)| {
        let before = src[..i].trim_end();
        let after = src[i + name.len()..].trim_start();
        before.ends_with("fn") && after.starts_with('(')
    });
    if defined {
        Ok(())
    } else {
        Err(ShaderError { slot: Some(slot), message: format!("must define `{signature}`"), line: 0, column: 0 })
    }
}

/// A validated set of shaders: the scene shader (None: `shader.wgsl` verbatim) and the post
/// passes. Made only by [`ShaderSet::base`] and [`ShaderSet::compose`], so its sources passed
/// naga.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderSet {
    spec: ModShaderSpec,
    scene: Option<String>,
    post: Vec<String>,
}

impl ShaderSet {
    /// No mod shaders: `shader.wgsl` as it is, no post pass.
    pub fn base() -> Self {
        Self::default()
    }

    /// Composes and validates `spec` (naga parse, validation and binding reflection), without
    /// touching the GPU. The base set for an empty spec.
    pub fn compose(spec: &ModShaderSpec) -> Result<Self, ShaderError> {
        for (slot, src) in [(ShaderSlot::Water, &spec.water), (ShaderSlot::Sky, &spec.sky)] {
            if src.is_some() {
                return Err(ShaderError {
                    slot: Some(slot),
                    message: "this slot has no hook in the renderer yet".into(),
                    line: 0,
                    column: 0,
                });
            }
        }
        if spec.post.len() > usize::from(u8::MAX) + 1 {
            return Err(ShaderError::host("too many post passes"));
        }
        let scene = if spec.lighting.is_some() || spec.fog.is_some() || spec.shadow.is_some() {
            Some(Self::compose_scene(spec)?)
        } else {
            None
        };
        let mut post = Vec::with_capacity(spec.post.len());
        for (i, src) in spec.post.iter().enumerate() {
            let slot = ShaderSlot::Post(u8::try_from(i).unwrap_or(u8::MAX));
            require_fn(
                slot,
                src,
                "avenue_post",
                "fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32>",
            )?;
            let mut c = Composed::new(FRAME_STRUCT);
            c.host(POST_PRELUDE);
            c.piece(slot, src);
            c.check(POST_BINDINGS, POST_ENTRIES)?;
            post.push(c.source);
        }
        Ok(Self { spec: spec.clone(), scene, post })
    }

    fn compose_scene(spec: &ModShaderSpec) -> Result<String, ShaderError> {
        let mut base = BASE_SCENE_WGSL.to_owned();
        for (anchor, hook) in [(VSOUT_ANCHOR, VSOUT_HOOK), (VS_EYE_ANCHOR, VS_EYE_HOOK)] {
            let (Some(at), 1) = (base.find(anchor), base.matches(anchor).count()) else {
                return Err(ShaderError::host("shader.wgsl has no vertex output to hook"));
            };
            base.insert_str(at + anchor.len(), hook);
        }
        let (Some(at), 1) = (base.find(FOG_ANCHOR), base.matches(FOG_ANCHOR).count()) else {
            return Err(ShaderError::host("shader.wgsl has no fog block to hook"));
        };
        let mut c = Composed::new(&base[..at]);
        c.host(FOG_HOOK);
        c.host(&base[at + FOG_ANCHOR.len()..]);
        c.host(FRAME_STRUCT);
        c.host(SHADOW_STRUCT);
        c.host(SCENE_PRELUDE);
        c.host(FLORA_CARD_WGSL);
        match &spec.lighting {
            Some(src) => {
                require_fn(
                    ShaderSlot::Lighting,
                    src,
                    "avenue_shade",
                    "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32>",
                )?;
                c.piece(ShaderSlot::Lighting, src);
            }
            None => c.host(DEFAULT_SHADE),
        }
        match &spec.shadow {
            Some(src) => {
                require_fn(
                    ShaderSlot::Shadow,
                    src,
                    "avenue_shadow",
                    "fn avenue_shadow(c: vec4<f32>, s: ShadeIn) -> vec4<f32>",
                )?;
                c.piece(ShaderSlot::Shadow, src);
            }
            None => c.host(DEFAULT_SHADOW),
        }
        match &spec.fog {
            Some(src) => {
                require_fn(ShaderSlot::Fog, src, "avenue_fog", "fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32>")?;
                c.piece(ShaderSlot::Fog, src);
            }
            None => c.host(DEFAULT_FOG),
        }
        c.check(SCENE_BINDINGS, SCENE_ENTRIES)?;
        Ok(c.source)
    }

    /// The spec this set was composed from (empty for the base set).
    pub fn spec(&self) -> &ModShaderSpec {
        &self.spec
    }

    /// Whether this is the base set (no mod shader of any slot).
    pub fn is_base(&self) -> bool {
        self.scene.is_none() && self.post.is_empty()
    }

    /// Whether this set gets the shadow map: a Lighting or Shadow slot is installed.
    pub fn wants_shadow_map(&self) -> bool {
        self.spec.lighting.is_some() || self.spec.shadow.is_some()
    }

    /// The composed scene shader; None when the scene uses `shader.wgsl` verbatim.
    pub fn scene_source(&self) -> Option<&str> {
        self.scene.as_deref()
    }

    /// The scene shader the renderer compiles: the composed one, else `shader.wgsl`.
    pub fn effective_scene_source(&self) -> &str {
        self.scene.as_deref().unwrap_or(BASE_SCENE_WGSL)
    }

    /// The post passes' composed modules, in order.
    pub fn post_sources(&self) -> &[String] {
        &self.post
    }
}

/// The colour targets a post chain renders into (ping-pong), made for one size.
struct PostTargets {
    size: (u32, u32),
    tex: [wgpu::Texture; 2],
    view: [wgpu::TextureView; 2],
    /// Bind groups of the post passes, reused while the scene's colour view and depth texture stay the same handles. Dropped with the targets on a resize or a shader change.
    bind_groups: Option<PostBindGroups>,
}

/// The three distinct inputs of a post chain: the scene colour (first pass) and each ping-pong target. `color` and `depth` are held so a replaced scene target is noticed by handle comparison.
struct PostBindGroups {
    color: wgpu::TextureView,
    depth: wgpu::Texture,
    groups: [wgpu::BindGroup; 3],
}

/// The shadow resources of a modded scene: the depth map with its comparison sampler and
/// [`ShadowBlock`] buffer, and (for a real map) the casters' pipeline and bind group. A set without
/// a Lighting or Shadow slot gets a 1x1 stand-in, so the scene's group 2 is always complete.
#[derive(Clone)]
struct ShadowMap {
    size: u32,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    /// The casters' pipelines (32-byte vertices, then 24-byte retained ones) and group 1.
    caster: Option<(wgpu::RenderPipeline, wgpu::RenderPipeline, wgpu::BindGroup)>,
}

/// The renderer's mod shader state on the GPU: the active set, its compiled scene module and
/// post pipelines, the frame block's buffer, the shadow map, and the post chain's targets.
pub struct ShaderRegistry {
    active: Arc<ShaderSet>,
    block: FrameBlock,
    frame_buf: wgpu::Buffer,
    /// Group 2 of the modded scene pipelines (frame block and shadow map); made with the set.
    frame_bgl: wgpu::BindGroupLayout,
    frame_bg: Option<wgpu::BindGroup>,
    /// The scene's groups 0 (the draws' state blocks) and 1 (textures), which the casters'
    /// pipelines read too.
    uniform_bgl: wgpu::BindGroupLayout,
    tex_bgl: wgpu::BindGroupLayout,
    shadow: Option<ShadowMap>,
    /// The light's view-projection the host gave (`Renderer::set_shadow_light_vp`).
    light_vp: Option<[[f32; 4]; 4]>,
    /// The shadow map must be cleared before it is drawn or read again (new map, new light).
    shadow_dirty: bool,
    /// Pipeline layout of the modded scene pipelines: the base groups and the frame block.
    scene_layout: wgpu::PipelineLayout,
    scene_module: Option<wgpu::ShaderModule>,
    post_bgl: wgpu::BindGroupLayout,
    post_layout: wgpu::PipelineLayout,
    post_sampler: wgpu::Sampler,
    post_pipelines: Vec<wgpu::RenderPipeline>,
    post_targets: Option<PostTargets>,
}

impl ShaderRegistry {
    /// The base set on `device`; `uniform_bgl` and `tex_bgl` are the scene's groups 0 and 1.
    pub(super) fn new(
        device: &wgpu::Device,
        uniform_bgl: &wgpu::BindGroupLayout,
        tex_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let frame_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(FRAME_BLOCK_SIZE),
            },
            count: None,
        };
        // Layouts only: no GPU memory until a modded set is installed.
        let frame_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame block"),
            entries: &[
                frame_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                shadow_entry(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let frame_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame block"),
            size: FRAME_BLOCK_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("modded scene"),
            bind_group_layouts: &[Some(uniform_bgl), Some(tex_bgl), Some(&frame_bgl)],
            immediate_size: 0,
        });
        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post pass"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                frame_entry(3),
            ],
        });
        let post_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post pass"),
            bind_group_layouts: &[Some(&post_bgl)],
            immediate_size: 0,
        });
        let post_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post pass"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            active: Arc::new(ShaderSet::base()),
            block: FrameBlock::default(),
            frame_buf,
            frame_bgl,
            frame_bg: None,
            uniform_bgl: uniform_bgl.clone(),
            tex_bgl: tex_bgl.clone(),
            shadow: None,
            light_vp: None,
            shadow_dirty: false,
            scene_layout,
            scene_module: None,
            post_bgl,
            post_layout,
            post_sampler,
            post_pipelines: Vec::new(),
            post_targets: None,
        }
    }

    /// The active set.
    pub fn active(&self) -> &Arc<ShaderSet> {
        &self.active
    }

    /// The last frame block the host set.
    pub fn frame_block(&self) -> FrameBlock {
        self.block
    }

    /// Whether draws outside a readback scope use the modded scene pipelines.
    pub(super) fn scene_modded(&self) -> bool {
        self.scene_module.is_some()
    }

    pub(super) fn scene_module(&self) -> Option<&wgpu::ShaderModule> {
        self.scene_module.as_ref()
    }

    pub(super) fn scene_layout(&self) -> &wgpu::PipelineLayout {
        &self.scene_layout
    }

    /// Group 2 of the modded scene pipelines; made with every set that has a scene module.
    pub(super) fn frame_bind_group(&self) -> &wgpu::BindGroup {
        self.frame_bg.as_ref().expect("a modded scene set has its frame group")
    }

    /// Group 2 of the modded scene pipelines; None while the set has no scene module.
    pub(super) fn frame_bind_group_if_any(&self) -> Option<&wgpu::BindGroup> {
        self.frame_bg.as_ref()
    }

    /// The side of the shadow map; None without one (vanilla, or a set without a Lighting or
    /// Shadow slot, whose 1x1 stand-in does not count).
    pub fn shadow_map_size(&self) -> Option<u32> {
        self.shadow.as_ref().map(|m| m.size).filter(|&n| n == SHADOW_MAP_SIZE)
    }

    /// Whether shadow casters are drawn: a real shadow map and a light matrix.
    pub(super) fn shadow_active(&self) -> bool {
        self.light_vp.is_some() && self.shadow_map_size().is_some()
    }

    /// The casters' pipeline (for `compact` 24-byte vertices, or the full 32-byte ones), its
    /// group 1 and the map's view, while [`Self::shadow_active`].
    pub(super) fn shadow_caster(
        &self,
        compact: bool,
    ) -> Option<(&wgpu::RenderPipeline, &wgpu::BindGroup, &wgpu::TextureView)> {
        if !self.shadow_active() {
            return None;
        }
        let m = self.shadow.as_ref()?;
        let (full, small, g) = m.caster.as_ref()?;
        Some((if compact { small } else { full }, g, &m.view))
    }

    /// Whether the next shadow pass must clear the map first; reading it resets the flag.
    pub(super) fn take_shadow_clear(&mut self) -> bool {
        std::mem::take(&mut self.shadow_dirty)
    }

    /// Whether the map waits for a clear (an active map is never read before it).
    pub(super) fn shadow_needs_clear(&self) -> bool {
        self.shadow_dirty && self.shadow_active()
    }

    /// The light's view-projection (world to wgpu clip space; None: no shadow pass). A new matrix
    /// clears the map before the next shadow pass, which then gathers the casters anew.
    pub(super) fn set_light_vp(&mut self, queue: &wgpu::Queue, light_vp: Option<[[f32; 4]; 4]>) {
        if self.light_vp != light_vp {
            self.shadow_dirty = true;
        }
        self.light_vp = light_vp;
        self.upload_shadow(queue);
    }

    pub(super) fn light_vp(&self) -> Option<[[f32; 4]; 4]> {
        self.light_vp
    }

    fn upload_shadow(&self, queue: &wgpu::Queue) {
        let Some(m) = &self.shadow else { return };
        let active = if self.shadow_active() { 1.0 } else { 0.0 };
        let b = ShadowBlock {
            light_vp: self.light_vp.unwrap_or(IDENTITY),
            inv_view: self.block.inv_view,
            info: [active, 1.0 / m.size.to_f32_lossy(), SHADOW_LOOKUP_BIAS, 0.0],
        };
        queue.write_buffer(&m.uniform, 0, bytemuck::bytes_of(&b));
    }

    /// The shadow map of `size` (with its casters' pipeline when it is the real one).
    fn make_shadow_map(&self, device: &wgpu::Device, size: u32) -> ShadowMap {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow map"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow block"),
            size: SHADOW_BLOCK_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let caster = (size == SHADOW_MAP_SIZE).then(|| self.make_caster(device, &uniform));
        ShadowMap { size, view, sampler, uniform, caster }
    }

    /// The casters' depth-only pipelines (`vs_shadow` and `fs_shadow`, [`caster_source`]) for 32-
    /// and 24-byte vertices, and their group 2 (groups 0 and 1 are the scene's).
    fn make_caster(
        &self,
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
    ) -> (wgpu::RenderPipeline, wgpu::RenderPipeline, wgpu::BindGroup) {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow casters"),
            entries: &[shadow_entry(0, wgpu::ShaderStages::VERTEX)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow casters"),
            bind_group_layouts: &[Some(&self.uniform_bgl), Some(&self.tex_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow casters"),
            source: wgpu::ShaderSource::Wgsl(caster_source().into()),
        });
        // The scene's vertex layouts (render.rs `make_pipeline`): position, colour, uv0 and uv1
        // in 32 bytes, or 24 with uv1 from the scene's zero instance buffer.
        let attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 12, shader_location: 1 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 16, shader_location: 2 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 24, shader_location: 3 },
        ];
        let uv1 = [wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 3 }];
        let blocks = [wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 0, shader_location: 4 }];
        let pipeline = |compact: bool| {
            let (stride, attrs) = if compact { (24, &attrs[..3]) } else { (32, &attrs[..]) };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow casters"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_shadow"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: stride,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: attrs,
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: 4,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &blocks,
                        }),
                        compact.then_some(wgpu::VertexBufferLayout {
                            array_stride: 8,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &uv1,
                        }),
                    ],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_shadow"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState { constant: 1, slope_scale: 1.0, clamp: 0.0 },
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let (full, small) = (pipeline(false), pipeline(true));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow casters"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        (full, small, group)
    }

    pub(super) fn has_post(&self) -> bool {
        !self.post_pipelines.is_empty()
    }

    /// Stores `block` and uploads it with the render target's `resolution`.
    // The block is stored by value; the caller hands over its only copy.
    #[allow(clippy::large_types_passed_by_value)]
    pub(super) fn set_frame_block(&mut self, queue: &wgpu::Queue, block: FrameBlock, target: (u32, u32)) {
        self.block = block;
        self.upload(queue, target);
        self.upload_shadow(queue);
    }

    fn upload(&mut self, queue: &wgpu::Queue, (w, h): (u32, u32)) {
        let (w, h) = (f32::from(u16::try_from(w).unwrap_or(u16::MAX)), f32::from(u16::try_from(h).unwrap_or(u16::MAX)));
        self.block.resolution = [w, h, 1.0 / w.max(1.0), 1.0 / h.max(1.0)];
        queue.write_buffer(&self.frame_buf, 0, bytemuck::bytes_of(&self.block));
    }

    /// Makes the GPU objects of `set` inside a validation error scope; nothing of `self` changes.
    /// `prewarm` builds the modded scene pipelines (with the new module) the swap will install.
    pub(super) fn build<P>(
        &self,
        device: &wgpu::Device,
        set: ShaderSet,
        prewarm: impl FnOnce(&wgpu::ShaderModule, &wgpu::PipelineLayout) -> P,
    ) -> Result<Prepared<P>, ShaderError> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let scene_module = set.scene_source().map(|src| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("modded scene"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            })
        });
        let warmed = scene_module.as_ref().map(|m| prewarm(m, &self.scene_layout));
        // The scene's group 2: the frame block and the shadow map (the real one only for a
        // Lighting or Shadow slot; the one in use is kept when it has the size wanted).
        let shadow = scene_module.as_ref().map(|_| {
            let size = if set.wants_shadow_map() { SHADOW_MAP_SIZE } else { 1 };
            match &self.shadow {
                Some(m) if m.size == size => m.clone(),
                _ => self.make_shadow_map(device, size),
            }
        });
        let frame_bg = shadow.as_ref().map(|m| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("frame block"),
                layout: &self.frame_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.frame_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&m.view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&m.sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: m.uniform.as_entire_binding() },
                ],
            })
        });
        let post_pipelines = set
            .post_sources()
            .iter()
            .map(|src| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("post pass"),
                    source: wgpu::ShaderSource::Wgsl(src.as_str().into()),
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("post pass"),
                    layout: Some(&self.post_layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_post"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs_post"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        targets: &[Some(super::render::COLOR_FORMAT.into())],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .collect();
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(ShaderError::host(format!("wgpu rejected the mod shaders: {e}")));
        }
        Ok(Prepared { set, scene_module, warmed, post_pipelines, shadow, frame_bg })
    }

    /// Makes `p` the active set (the caller drew what was queued with the old one).
    pub(super) fn swap<P>(&mut self, queue: &wgpu::Queue, p: Prepared<P>) -> Option<P> {
        self.active = Arc::new(p.set);
        self.scene_module = p.scene_module;
        let fresh = match (&self.shadow, &p.shadow) {
            (Some(a), Some(b)) => a.view != b.view,
            (_, b) => b.is_some(),
        };
        // A new map holds nothing yet: cleared before it is drawn or read.
        self.shadow_dirty |= fresh;
        self.shadow = p.shadow;
        self.frame_bg = p.frame_bg;
        self.upload_shadow(queue);
        self.post_pipelines = p.post_pipelines;
        if self.post_pipelines.is_empty() {
            self.post_targets = None;
        }
        p.warmed
    }

    /// Back to the base set.
    pub(super) fn clear(&mut self) {
        self.active = Arc::new(ShaderSet::base());
        self.scene_module = None;
        // Vanilla again: the shadow map and the scene's group 2 are freed.
        self.shadow = None;
        self.frame_bg = None;
        self.post_pipelines.clear();
        self.post_targets = None;
    }

    /// Runs the post chain on `color` / `depth` (of `size`) and submits it; the texture the last
    /// pass wrote. None without post passes.
    pub(super) fn run_post(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color: &wgpu::TextureView,
        depth: &wgpu::Texture,
        size: (u32, u32),
    ) -> Option<wgpu::Texture> {
        if self.post_pipelines.is_empty() {
            return None;
        }
        if self.block.resolution[..2] != [size.0, size.1].map(|v| f32::from(u16::try_from(v).unwrap_or(u16::MAX))) {
            self.upload(queue, size);
        }
        if self.post_targets.as_ref().is_none_or(|t| t.size != size) {
            let make = || {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("post target"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: super::render::COLOR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            };
            let tex = [make(), make()];
            let view = [
                tex[0].create_view(&wgpu::TextureViewDescriptor::default()),
                tex[1].create_view(&wgpu::TextureViewDescriptor::default()),
            ];
            self.post_targets = Some(PostTargets { size, tex, view, bind_groups: None });
        }
        let targets = self.post_targets.as_mut()?;
        if targets.bind_groups.as_ref().is_none_or(|b| b.color != *color || b.depth != *depth) {
            let depth_view = depth.create_view(&wgpu::TextureViewDescriptor {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            });
            let make = |src: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("post pass"),
                    layout: &self.post_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth_view) },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                        },
                        wgpu::BindGroupEntry { binding: 3, resource: self.frame_buf.as_entire_binding() },
                    ],
                })
            };
            let groups = [make(color), make(&targets.view[0]), make(&targets.view[1])];
            targets.bind_groups = Some(PostBindGroups { color: color.clone(), depth: depth.clone(), groups });
        }
        let targets = &*targets;
        let groups = &targets.bind_groups.as_ref()?.groups;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("post chain") });
        let mut last = 0;
        for (i, pipeline) in self.post_pipelines.iter().enumerate() {
            let bg = &groups[if i == 0 { 0 } else { 1 + (i - 1) % 2 }];
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.view[i % 2],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
            last = i % 2;
        }
        queue.submit([enc.finish()]);
        Some(targets.tex[last].clone())
    }
}

/// GPU objects of a set made by [`ShaderRegistry::build`], not yet active.
pub(super) struct Prepared<P> {
    set: ShaderSet,
    scene_module: Option<wgpu::ShaderModule>,
    warmed: Option<P>,
    post_pipelines: Vec<wgpu::RenderPipeline>,
    shadow: Option<ShadowMap>,
    frame_bg: Option<wgpu::BindGroup>,
}

/// A [`ShadowBlock`] uniform binding.
fn shadow_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(SHADOW_BLOCK_SIZE),
        },
        count: None,
    }
}

/// The shadow casters' module: `shader.wgsl`, [`SHADOW_STRUCT`], [`CASTER_TAIL`] and
/// [`FLORA_CARD_WGSL`].
pub fn caster_source() -> String {
    format!("{BASE_SCENE_WGSL}{SHADOW_STRUCT}{CASTER_TAIL}{FLORA_CARD_WGSL}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The base shader passes the same naga checks a composed one does (empty capabilities).
    #[test]
    fn base_shader_validates() {
        let c = Composed::new(BASE_SCENE_WGSL);
        c.check(SCENE_BINDINGS, SCENE_ENTRIES).expect("shader.wgsl validates");
    }

    /// The fog block the scene slots hook is in shader.wgsl exactly once.
    #[test]
    fn fog_anchor_is_unique() {
        assert_eq!(BASE_SCENE_WGSL.matches(FOG_ANCHOR).count(), 1);
    }

    /// Exists only in Avenue (mod shaders): the shadow casters' module (shader.wgsl with `vs_shadow`
    /// and `fs_shadow`) passes naga, and the vertex-output anchors the scene composer patches are
    /// unique in shader.wgsl.
    #[test]
    fn caster_module_validates_and_anchors_are_unique() {
        let c = Composed::new(&caster_source());
        let bindings = [
            ("draws", 0, 0),
            ("camera_override", 0, 1),
            ("tex0", 1, 0),
            ("samp0", 1, 1),
            ("tex1", 1, 2),
            ("samp1", 1, 3),
            ("avenue_shadow_block", 2, 0),
        ];
        c.check(&bindings, &["vs_main", "fs_main", "vs_shadow", "fs_shadow"]).expect("caster module validates");
        for a in [VSOUT_ANCHOR, VS_EYE_ANCHOR] {
            assert_eq!(BASE_SCENE_WGSL.matches(a).count(), 1, "{a:?}");
        }
    }

    /// Exists only in Avenue: the draw class rides in a spare word of the state block, as a float.
    #[test]
    fn draw_class_ids() {
        let all = [
            DrawClass::Unknown,
            DrawClass::Terrain,
            DrawClass::Building,
            DrawClass::Prop,
            DrawClass::Water,
            DrawClass::Cloud,
            DrawClass::Ui,
            DrawClass::GameShadow,
            DrawClass::Dynamic,
            DrawClass::Flora,
            DrawClass::GroundCover,
        ];
        assert_eq!(all.map(DrawClass::id), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(
            all.map(DrawClass::casts_shadow),
            [false, true, true, true, false, false, false, false, false, true, true]
        );
    }

    /// Behaviour: a plant at least half as tall as its box is wide is flora (its shadow stands up at its foot); a
    /// lower, wider one is ground cover. Why: the game's tree models (one oak 12 x 16 x 12, a five-oak clump
    /// 25 x 20 x 25, a lot palm 3 x 5 x 3) hold trees whose trunks stand near the middle of the picture, while its
    /// scrub clumps (30 x 4 x 30) spread many low bushes in depth, which no single upright card can hold.
    #[test]
    fn plants_are_flora_or_ground_cover_by_their_shape() {
        for size in [[12.0, 16.2, 12.0], [25.0, 20.0, 25.0], [3.0, 5.0, 3.0], [22.0, 20.0, 20.0]] {
            assert_eq!(DrawClass::of_plant(size), DrawClass::Flora, "{size:?}");
        }
        for size in [[30.0, 4.0, 30.0], [15.0, 3.3, 15.0], [22.0, 4.1, 23.0], [0.0, 0.0, 0.0]] {
            assert_eq!(DrawClass::of_plant(size), DrawClass::GroundCover, "{size:?}");
        }
    }

    /// An empty spec is the base set: shader.wgsl verbatim, no post pass.
    #[test]
    fn empty_spec_is_base() {
        let s = ShaderSet::compose(&ModShaderSpec::default()).unwrap();
        assert!(s.is_base());
        assert_eq!(s.effective_scene_source(), BASE_SCENE_WGSL);
    }

    /// Default slot functions compose and validate (a lighting-only mod keeps GL linear fog).
    #[test]
    fn lighting_only_composes() {
        let spec = ModShaderSpec {
            lighting: Some(
                "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {\n    return base * frame.params[0];\n}"
                    .into(),
            ),
            ..Default::default()
        };
        let s = ShaderSet::compose(&spec).unwrap();
        assert!(s.scene_source().unwrap().contains("fn avenue_fog"));
    }

    /// A syntax error is reported at its line and column in the mod's own source.
    #[test]
    fn syntax_error_maps_to_slot_line() {
        let spec = ModShaderSpec {
            fog: Some(
                "fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {\n    let x = 1.0\n    return c;\n}".into(),
            ),
            ..Default::default()
        };
        let e = ShaderSet::compose(&spec).unwrap_err();
        assert_eq!(e.slot, Some(ShaderSlot::Fog));
        assert_eq!((e.line, e.column), (3, 5), "{e}");
    }

    /// A mod declaring its own resource is rejected at the declaration.
    #[test]
    fn foreign_binding_is_rejected() {
        let spec = ModShaderSpec {
            post: vec![
                "@group(0) @binding(7) var<storage, read_write> leak: array<u32>;\nfn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32> {\n    return color;\n}"
                    .into(),
            ],
            ..Default::default()
        };
        let e = ShaderSet::compose(&spec).unwrap_err();
        assert_eq!(e.slot, Some(ShaderSlot::Post(0)));
        assert_eq!(e.line, 1, "{e}");
        assert!(e.message.contains("not allowed"), "{e}");
    }

    /// A mod adding an entry point is rejected.
    #[test]
    fn foreign_entry_point_is_rejected() {
        let spec = ModShaderSpec {
            lighting: Some(
                "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {\n    return base;\n}\n@compute @workgroup_size(1)\nfn evil() {}"
                    .into(),
            ),
            ..Default::default()
        };
        let e = ShaderSet::compose(&spec).unwrap_err();
        assert!(e.message.contains("entry point"), "{e}");
    }

    /// A slot source without its function says which one it must define.
    #[test]
    fn missing_slot_function_is_named() {
        let spec = ModShaderSpec { post: vec!["fn other() {}".into()], ..Default::default() };
        let e = ShaderSet::compose(&spec).unwrap_err();
        assert!(e.message.contains("avenue_post"), "{e}");
    }
}
