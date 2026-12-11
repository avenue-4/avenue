//! The lighting look-up image (`ImageARGB8`) and its sampler.

/// The image as `SampleColorLerp` reads it. Each pixel is a u32 in little-endian ARGB, so byte 0
/// is blue. The width, height and row pitch in pixels are stored alongside it.
#[derive(Clone, Debug, Default)]
pub struct ImageARGB8 {
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
    pub pitch: i32,
}

/// Float constants: -0.5, 12582912.0 (1.5 * 2^23) and 0.5.
const MINUS_HALF: f32 = -0.5;
const ROUND_MAGIC: f32 = 12_582_912.0;
const HALF: f32 = 0.5;
/// Reciprocal of 255 as a raw f32 bit pattern, used to scale bytes to the 0..1 range.
const INV_255: f32 = f32::from_bits(0x3b80_8081);

/// The inline floor of `SampleColorLerp`: `(x + -0.5) + 1.5*2^23` read as bits, minus
/// 0x4b400000 (round to nearest even of x - 0.5); when `x` equals that plus one, the plus one.
fn fast_floor(x: f32) -> u32 {
    let t = ((x + MINUS_HALF) + ROUND_MAGIC).to_bits();
    let lo = t.wrapping_sub(0x4b40_0000);
    let hi = t.wrapping_sub(0x4b3f_ffff);
    if x == (hi.cast_signed()).to_f32_lossy() { hi } else { lo }
}

/// The inline ceil: `(0.5 + x) + 1.5*2^23`, minus 0x4b400000; when `x` equals that minus one,
/// the minus one.
fn fast_ceil(x: f32) -> u32 {
    let t = ((HALF + x) + ROUND_MAGIC).to_bits();
    let hi = t.wrapping_sub(0x4b40_0000);
    let lo = t.wrapping_sub(0x4b40_0001);
    if x == (lo.cast_signed()).to_f32_lossy() { lo } else { hi }
}

impl ImageARGB8 {
    /// Samples the image at (u, v). The row is floor(height * v). Along that row, the two pixels at floor and ceil of width * u are linearly interpolated per channel (bytes 0, 1 and 2 scaled by 1/255), weighted by the fractional part of width * u. Returns the resulting RGB color.
    pub fn sample_color_lerp(&self, u: f32, v: f32) -> [f32; 3] {
        let max_x = self.width.max(1).cast_unsigned() - 1;
        let max_y = self.height.max(1).cast_unsigned() - 1;
        let u = if u.is_nan() { 0.0 } else { u.clamp(0.0, 1.0) };
        let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        let x = self.width.to_f32_lossy() * u;
        let x0 = fast_floor(x).min(max_x);
        let x1 = fast_ceil(x).min(max_x);
        let y = self.height.to_f32_lossy() * v;
        let row = fast_floor(y).min(max_y).wrapping_mul(self.pitch.cast_unsigned());
        let px = |i: u32| self.pixels.get(i as usize).copied().unwrap_or(0);
        let p0 = px(row.wrapping_add(x0));
        let p1 = px(row.wrapping_add(x1));
        let c0 = [
            f32::from(p0.trunc::<u8>()) * INV_255,
            f32::from((p0 >> 8).trunc::<u8>()) * INV_255,
            f32::from((p0 >> 16).trunc::<u8>()) * INV_255,
        ];
        let c1 = [
            f32::from(p1.trunc::<u8>()) * INV_255,
            f32::from((p1 >> 8).trunc::<u8>()) * INV_255,
            f32::from((p1 >> 16).trunc::<u8>()) * INV_255,
        ];
        let t = x - (x0.cast_signed()).to_f32_lossy();
        [(c1[0] - c0[0]) * t + c0[0], (c1[1] - c0[1]) * t + c0[1], (c1[2] - c0[2]) * t + c0[2]]
    }
}

// ---------------------------------------------------------------------------------------------
// LightingManager (R8-O0-06a; the slots marked "(R8-O0-06b)" are the other sheet's).
// ---------------------------------------------------------------------------------------------

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{
    BoundingBox, ColorARGB8, IntRect, LightingManagerInterface, Matrix3, Matrix4, ModelInstanceInterface, Object,
    PropertyHolderInterface, TerrainInterface, TerrainMapInterface, Transform, Vector2, Vector3,
};
use av_iface::{GridRect, PersistResourceKey, ResExemplarInterface};
use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};

/// Interface ID for `Object`, served by the object at its base address.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Interface ID for `MessageTarget2Interface`, served by the subobject at offset 8.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID for `LightingManagerInterface`, served by the object at its base address.
pub const IID_LIGHTING_MANAGER: u32 = 0x681b_d52a;

/// Messages registered on init and removed on shutdown, in this order.
pub const LIGHTING_MESSAGES: [u32; 7] = [
    <msg::ExemplarChanged as MessageId>::ID,
    <msg::EffectsParsed as MessageId>::ID,
    <msg::CityInitA as MessageId>::ID,
    <msg::PostViewZoom as MessageId>::ID,
    <msg::LongTerrainOperationBegin as MessageId>::ID,
    <msg::SeaportRebuildWaterMap as MessageId>::ID,
    <msg::TerrainEditA as MessageId>::ID,
];

/// Property IDs read when loading lighting properties and when fetching decal shadow parameters.
pub mod prop {
    pub const TEXTURE_FLOOR: u32 = 0x2918_9beb;
    pub const USE_ENVIRONMENT_MAP: u32 = 0x2918_9bec;
    pub const TEST_ENVIRONMENT_MAP: u32 = 0x2918_9bed;
    pub const TERRAIN_SHADOW_AMOUNT: u32 = 0x2918_9bee;
    pub const TEST_TERRAIN_SHADOWING: u32 = 0x2918_9bef;
    pub const DAYTIME_LIGHT: u32 = 0x2918_9bf0;
    pub const NIGHTTIME_LIGHT: u32 = 0x09b6_d6ae;
    pub const FLORA_TERRAIN_SHADOW_AMOUNT: u32 = 0x2918_9bf1;
    pub const MODEL_TERRAIN_SHADOW_AMOUNT: u32 = 0x2918_9bf2;
    pub const AUTOMATA_TERRAIN_SHADOW_AMOUNT: u32 = 0x2918_9bf3;
    pub const SCATTER_COLOR: u32 = 0x2918_9bf4;
    pub const SCATTER_STRENGTH: u32 = 0x2918_9bf5;
    pub const LIGHTING_UPDATE_DELTA: u32 = 0x2918_9bf6;
    pub const NIGHT_THRESHOLD: u32 = 0x2918_9bf7;
    pub const SHADOW_STRENGTH: u32 = 0x0854_89cc;
    pub const SHADOW_THRESHOLD: u32 = 0x0854_89cd;
    pub const SHADOW_TEXTURE_ID: u32 = 0x0854_89c8;
    pub const SHADOW_OFFSET: u32 = 0x0854_89c9;
    pub const SHADOW_SIZE: u32 = 0x0854_89ca;
    pub const SHADOW_COLOR: u32 = 0x0854_89cb;
    pub const SUN_DIRECTION: u32 = 0x0854_89ce;
    pub const SUN_PITCH: u32 = 0x0854_89cf;
    pub const HILL_SHADOW_STRENGTH: u32 = 0x0854_89d0;
    pub const HILL_SHADOW_WARP: u32 = 0x0854_89d1;
    pub const HILL_SHADOW_FADE_DEPTH: u32 = 0x0854_89d2;
    pub const NIGHT_SHADOW_FADE: u32 = 0x0854_89d3;
}

/// Module-level lighting state with its initial values. `ReadProperties` overwrites these. They are process-wide globals, held here per thread since the game only uses one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightingTuning {
    pub daytime_light: Vector3,
    pub nighttime_light: Vector3,
    pub scatter_color: Vector3,
    pub lighting_update_delta: f32,
    pub night_threshold: f32,
    pub model_terrain_shadow_amount: f32,
    pub flora_terrain_shadow_amount: f32,
    pub automata_terrain_shadow_amount: f32,
    pub terrain_shadow_amount: f32,
    pub shadow_strength: f32,
    pub hill_shadow_fade_depth: f32,
    pub night_shadow_fade: f32,
    pub shadow_texture_id: u32,
    pub shadow_size: f32,
    pub use_environment_map: bool,
    pub texture_floor: f32,
    pub scatter_strength: f32,
    pub sun_direction: f32,
    pub sun_pitch: f32,
    pub hill_shadow_strength: f32,
    pub hill_shadow_warp: f32,
    pub shadow_offset: Vector2,
    pub shadow_color: Vector3,
    pub test_environment_map: bool,
    pub test_terrain_shadowing: bool,
    pub shadow_threshold: f32,
}

impl Default for LightingTuning {
    fn default() -> Self {
        let one = Vector3 { x: 1.0, y: 1.0, z: 1.0 };
        Self {
            daytime_light: one,
            nighttime_light: one,
            scatter_color: Vector3 { x: 0.0, y: 0.5, z: 1.0 },
            lighting_update_delta: f32::from_bits(0x38d1_b717),
            night_threshold: f32::from_bits(0x3f4c_cccd),
            model_terrain_shadow_amount: f32::from_bits(0x3f19_999a),
            flora_terrain_shadow_amount: f32::from_bits(0x3f19_999a),
            automata_terrain_shadow_amount: f32::from_bits(0x3f19_999a),
            terrain_shadow_amount: f32::from_bits(0x3f19_999a),
            shadow_strength: 0.5,
            hill_shadow_fade_depth: 50.0,
            night_shadow_fade: f32::from_bits(0x3f19_999a),
            shadow_texture_id: 0x0917_660e,
            shadow_size: 8.0,
            use_environment_map: true,
            texture_floor: f32::from_bits(0x3dcc_cccd),
            scatter_strength: 0.5,
            sun_direction: 90.0,
            sun_pitch: 45.0,
            hill_shadow_strength: 1.0,
            hill_shadow_warp: f32::from_bits(0x3f33_3333),
            shadow_offset: Vector2 { x: 0.0, y: 0.0 },
            shadow_color: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
            test_environment_map: false,
            test_terrain_shadowing: false,
            shadow_threshold: 0.0,
        }
    }
}

thread_local! {
    static TUNING: Cell<LightingTuning> = Cell::new(LightingTuning::default());
}

/// The file statics as they are now.
pub fn tuning() -> LightingTuning {
    TUNING.with(std::cell::Cell::get)
}

/// Replaces the file statics (`ReadProperties`; tests).
pub fn set_tuning(t: LightingTuning) {
    TUNING.with(|c| c.set(t));
}

/// Computes sine and cosine of a single-precision angle, matching the `x86_64` libm results bit for bit.
fn sincosf(a: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(a)
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_u32;

/// Reads a float-array property from a holder: looks up the property by id, takes its value, and reads the count of `RefFloat32` values from it. Only the vector's size after a successful return is used, so a fresh local vector is sufficient.
pub(crate) fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<f32>> {
    let p = h.get_property(id)?;
    let v = p.get_property_value();
    Some(v.float32_values())
}

/// GetPropertyValue(holder, id, 3, float*), inlined in `ReadProperties`: only an array of
/// exactly three floats is copied.
fn prop_vec3(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vector3) {
    if let Some(v) = prop_vec_f32(h, id)
        && v.len() == 3
    {
        *out = Vector3 { x: v[0], y: v[1], z: v[2] };
    }
}

/// The same with two floats (kShadowOffset).
fn prop_vec2(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vector2) {
    if let Some(v) = prop_vec_f32(h, id)
        && v.len() == 2
    {
        *out = Vector2 { x: v[0], y: v[1] };
    }
}

/// The inline curve lookup of `SetTimeDependentLightingValues`: `x = (n - 1) * t`, the index is
/// the inline floor of `x` and the fraction is `x - index`.
fn curve_pos(last: u32, t: f32) -> (usize, f32) {
    let x = last.to_f32_lossy() * t;
    let i = fast_floor(x);
    (i as usize, x - i.to_f32_lossy())
}

/// Lerp between two curve keys as the original does it: `t*b + (1-t)*a` per channel.
fn curve_vec3(c: &[Vector3], last: u32, t: f32) -> Vector3 {
    let Some(&first) = c.first() else {
        return Vector3::default();
    };
    if last == 0 || c.len() == 1 {
        return first;
    }
    let (i, f) = curve_pos(last, t);
    let i = i.min(c.len() - 1);
    if f > 0.0 {
        let a = 1.0 - f;
        let (p, q) = (c[i], c.get(i + 1).copied().unwrap_or(c[i]));
        Vector3 { x: f * q.x + a * p.x, y: f * q.y + a * p.y, z: f * q.z + a * p.z }
    } else {
        c[i]
    }
}

/// Builds a 64x64 test image: opaque black, with green below row 32 and red right of column 32 (bytes 0..2 are blue, green, red).
pub fn make_test_pattern() -> Box<ImageARGB8> {
    let mut img = ImageARGB8 { pixels: vec![0; 4096], width: 64, height: 64, pitch: 64 };
    for y in 0..64u32 {
        let row = if y > 32 { 0xff00_ff00u32 } else { 0xff00_0000 };
        for x in 0..64u32 {
            let i = (img.pitch.cast_unsigned()).wrapping_mul(y).wrapping_add(x) as usize;
            img.pixels[i] = (if x > 32 { 255 } else { 0 }) | row;
        }
    }
    Box::new(img)
}

/// Each pixel read via `get_pixel(x, y)` is converted from RGBA to ARGB8 byte order with `bswap32(rotl(p, 8))`.
///
/// Returns `None` when the dimensions overflow or exceed [`MAX_COLOR_MAP_DIM`] in either direction.
pub fn color_map_from_pixels(width: u32, height: u32, get_pixel: impl Fn(u32, u32) -> u32) -> Option<Box<ImageARGB8>> {
    if width > MAX_COLOR_MAP_DIM || height > MAX_COLOR_MAP_DIM {
        return None;
    }
    let count = width.checked_mul(height)?;
    let mut img = ImageARGB8 {
        pixels: vec![0; count as usize],
        width: width.cast_signed(),
        height: height.cast_signed(),
        pitch: width.cast_signed(),
    };
    for y in 0..height {
        for x in 0..width {
            let p = get_pixel(x, y);
            img.pixels[(width.wrapping_mul(y).wrapping_add(x)) as usize] = p.rotate_left(8).swap_bytes();
        }
    }
    Some(Box::new(img))
}

/// Largest accepted colour map width or height; larger decoded images are rejected.
pub const MAX_COLOR_MAP_DIM: u32 = 4096;

/// The resource group that `create_color_map` loads the lighting colour maps from. It is passed as a signed value, -1458073007.
pub const COLOR_MAP_GROUP: u32 = 0xa917_9251;

/// Loads the buffer for `id` from [`COLOR_MAP_GROUP`] with colour type 9, and returns None if the load fails.
/// Otherwise it reads the buffer's width and height and converts its pixels with [`color_map_from_pixels`].
/// The buffer is loaded by `avenue::sl::sl_buffer_load` through `ctx().app_statics()`, which decodes a PNG into an ARGB8888 buffer.
pub fn create_color_map(id: u32) -> Option<Box<ImageARGB8>> {
    let buf = crate::app_statics::sl_buffer_load(0, COLOR_MAP_GROUP, id)?;
    color_map_from_pixels(buf.width(), buf.height(), |x, y| buf.get_pixel(x, y))
}

/// Maps the hill shadow rectangle `r` (x0, z0, x1, z1) back to terrain cells for rotation `rot`. Other rotations leave `out` untouched.
pub fn hill_to_terrain_rect(rot: i32, w: i32, h: i32, r: &[i32; 4], out: &mut [i32; 4]) {
    match rot {
        0 => *out = [r[1], r[0], r[3], r[2]],
        1 => {
            let m = w.wrapping_sub(1);
            *out = [m.wrapping_sub(r[2]), r[1], m.wrapping_sub(r[0]), r[3]];
        }
        2 => {
            let m = w.wrapping_sub(1);
            let n = h.wrapping_sub(1);
            *out = [m.wrapping_sub(r[3]), n.wrapping_sub(r[2]), m.wrapping_sub(r[1]), n.wrapping_sub(r[0])];
        }
        3 => {
            let n = h.wrapping_sub(1);
            *out = [r[0], n.wrapping_sub(r[3]), r[2], n.wrapping_sub(r[1])];
        }
        _ => {}
    }
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The plain-data core of [`LightingManager`]: every field is owned data with no interior mutability, so it is `Send + Sync`.
#[derive(Clone, Debug)]
pub struct LightingState {
    /// Whether Init has run.
    pub initialized: bool,
    /// Cleared by Shutdown, set by `DoZoomAndRotationChange`.
    pub zoom_rotation_ready: bool,
    /// The hour of the day (11.0 at construction).
    pub time_of_day: f32,
    /// The month (`SetTimeOfDay`), read as int by `SetTimeDependentLightingValues`.
    pub month: i32,
    /// Whether it is night (`IsNight`).
    pub night: bool,
    /// Light colour along the day (8 keys).
    pub light_curve: Vec<Vector3>,
    /// Scatter strength along the day.
    pub scatter_curve: Vec<f32>,
    /// Scatter colour along the day.
    pub scatter_color_curve: Vec<Vector3>,
    /// The light vector the hill shadows bend the terrain normal toward.
    pub hill_shadow_light: Vector3,
    /// Set in `DoZoomAndRotationChange`.
    pub fill_light_dir: Vector3,
    /// `GetShadowDirection`.
    pub shadow_direction: Vector3,
    /// The floor texture's colour times the global light.
    pub floor_color: Vector3,
    /// The two rows (x, z weights) that map a direction to the environment map.
    pub env_u: Vector2,
    pub env_v: Vector2,
    /// `GetGlobalLight`.
    pub global_light: Vector3,
    /// The light of the time of day, before the tint.
    pub base_light: Vector3,
    /// Set in `SetTimeOfDay`.
    pub last_sent_light_bits: [u32; 6],
    /// The daytime weighting (`SetTimeOfDay`; 1.0 at construction).
    pub day_factor: f32,
    /// The night weighting (`SetTimeOfDay`), `GetShadowStrengthFromLocation`.
    pub night_factor: f32,
    /// The four colour maps (environment, environment colours, light along the day and year,
    /// scatter along the day and year).
    pub env_map: Option<Box<ImageARGB8>>,
    pub env_color_map: Option<Box<ImageARGB8>>,
    pub light_map: Option<Box<ImageARGB8>>,
    pub scatter_map: Option<Box<ImageARGB8>>,
    /// Set by Init: the darkest red of the light map.
    pub darkest_light: f32,
    /// The sun vector (`ReadProperties`).
    pub sun: Vector3,
    /// `GetVertexColors`' light colours per axis side (+x, -x, +y, -y, +z, -z, three floats each;
    /// `DoZoomAndRotationChange` fills them).
    pub axis_colors: [f32; 18],
    /// The terrain cell counts; the vertex counts (as floats).
    pub cells_x: f32,
    pub cells_z: f32,
    pub verts_x: f32,
    pub verts_z: f32,
    /// The terrain size in metres; the cell width, and its inverse.
    pub size_x: f32,
    pub size_z: f32,
    pub cell_width: f32,
    pub inv_cell_width: f32,
    /// Set in `DoZoomAndRotationChange`.
    pub haze_origin_and_dir: [f32; 6],
    /// The current scatter level.
    pub scatter_strength: f32,
    /// The current scatter colour.
    pub scatter_color: Vector3,
    /// Whether a tint is set; its colour; its amount.
    pub tint_on: bool,
    pub tint_color: Vector3,
    pub tint_amount: f32,
    /// Terrain elevations in hill-shadow order.
    pub heights: Vec<f32>,
    /// The height of the shadow crest over each vertex.
    pub shadow_heights: Vec<f32>,
    /// Sweep scratch: the shadow crest along the row being swept, kept between sweeps so a sweep allocates nothing.
    pub crest: Vec<f32>,
    /// `DoMessage`.
    pub batching: u8,
    /// An int rectangle (`DoMessage`).
    pub pending_rect: [i32; 4],
    /// What `FindHillShadows` changed (first column, first row, last column, last row).
    pub hill_rect: [i32; 4],
    /// Index = x * `stride_x` + z * `stride_z` + offset into `heights` and `shadow_heights`.
    pub stride_x: u32,
    pub stride_z: u32,
    pub index_offset: u32,
    /// Whether hill shadows are on. Set at init when render property 12 is above 1.
    pub hill_shadows: bool,
}

/// Holds only the fields these functions use.
/// Drop releases all of these: it frees the vectors `shadow_heights`, `heights`,
/// `scatter_color_curve`, `scatter_curve` and `light_curve`, and releases `terrain`,
/// `terrain_map` and `properties`.
pub struct LightingManager {
    /// Self handle: the message target that Init/Shutdown (interface methods the game calls
    /// through `&dyn`) pass to MS2; no `Rc` reaches them.
    pub me: RefCell<Weak<LightingManager>>,
    /// The lighting properties (a property holder of the exemplar Init loads).
    pub properties: RefCell<Option<Rc<dyn PropertyHolderInterface>>>,
    pub terrain_map: RefCell<Option<Rc<dyn TerrainMapInterface>>>,
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// All plain data of the manager behind one cell; borrows are never held across a COM call.
    pub st: RefCell<LightingState>,
}

impl LightingState {
    /// The state of a manager that has not been initialised.
    pub fn blank() -> Self {
        let one = Vector3 { x: 1.0, y: 1.0, z: 1.0 };
        let zero = Vector3::default();
        Self {
            initialized: false,
            zoom_rotation_ready: false,
            time_of_day: f32::from_bits(1_093_664_768), // 11.0
            month: 0,
            night: false,
            light_curve: Vec::new(),
            scatter_curve: Vec::new(),
            scatter_color_curve: Vec::new(),
            hill_shadow_light: zero,
            fill_light_dir: zero,
            shadow_direction: zero,
            floor_color: zero,
            env_u: Vector2::default(),
            env_v: Vector2::default(),
            global_light: one,
            base_light: one,
            last_sent_light_bits: [0; 6],
            day_factor: 1.0,
            night_factor: 0.0,
            env_map: None,
            env_color_map: None,
            light_map: None,
            scatter_map: None,
            darkest_light: 0.0,
            sun: Vector3 { x: 1.0, y: -1.0, z: -1.0 },
            axis_colors: [0.0; 18],
            cells_x: 0.0,
            cells_z: 0.0,
            verts_x: 0.0,
            verts_z: 0.0,
            size_x: 0.0,
            size_z: 0.0,
            cell_width: 0.0,
            inv_cell_width: 0.0,
            haze_origin_and_dir: [0.0; 6],
            scatter_strength: 0.0,
            scatter_color: zero,
            tint_on: false,
            tint_color: one,
            tint_amount: 0.0,
            heights: Vec::new(),
            shadow_heights: Vec::new(),
            crest: Vec::new(),
            batching: 0,
            pending_rect: [0; 4],
            hill_rect: [0; 4],
            stride_x: 0,
            stride_z: 0,
            index_offset: 0,
            hill_shadows: false,
        }
    }
}

impl LightingState {
    /// How far the shadow crest at grid index `idx` stands above height `y`; 0 when the grid has no such vertex.
    pub fn shadow_depth_at(&self, idx: usize, y: f32) -> f32 {
        self.shadow_heights.get(idx).map_or(0.0, |s| *s - y)
    }

    /// The shadow depth over a point at height `y`: as [`Self::shadow_depth_at`], with the point first
    /// re-derived from the terrain height (`y - (y - terrain)`), as the colour getters compute it.
    pub fn shadow_depth_over_terrain(&self, idx: usize, y: f32) -> f32 {
        match (self.shadow_heights.get(idx), self.heights.get(idx)) {
            (Some(s), Some(h)) => *s - (y - (y - *h)),
            _ => 0.0,
        }
    }

    /// The shadow crest minus the terrain height at `idx`; 0 when either grid lacks the vertex.
    pub fn shadow_height_above_terrain(&self, idx: usize) -> f32 {
        match (self.shadow_heights.get(idx), self.heights.get(idx)) {
            (Some(s), Some(h)) => *s - *h,
            _ => 0.0,
        }
    }

    /// The light colour at (u, v) of the day and year: the light map when loaded, else the curve.
    pub fn base_light_at(&self, u: f32, v: f32) -> Vector3 {
        if let Some(img) = self.light_map.as_deref() {
            let c = img.sample_color_lerp(u, v);
            Vector3 { x: c[0], y: c[1], z: c[2] }
        } else {
            let last = (self.light_curve.len().trunc::<u32>()).wrapping_sub(1);
            curve_vec3(&self.light_curve, last, u)
        }
    }

    /// The scatter colour at (u, v): the scatter map when loaded, else the curve.
    pub fn scatter_color_at(&self, u: f32, v: f32) -> Vector3 {
        if let Some(img) = self.scatter_map.as_deref() {
            let c = img.sample_color_lerp(u, v);
            Vector3 { x: c[0], y: c[1], z: c[2] }
        } else {
            let last = (self.scatter_color_curve.len().trunc::<u32>()).wrapping_sub(1);
            curve_vec3(&self.scatter_color_curve, last, u)
        }
    }

    /// The scatter strength along the day; an empty curve gives 0.
    pub fn scatter_strength_at(&self, u: f32) -> f32 {
        let s = &self.scatter_curve;
        let last = (s.len().trunc::<u32>()).wrapping_sub(1);
        if s.is_empty() {
            0.0
        } else if last == 0 {
            s[0]
        } else {
            let (i, f) = curve_pos(last, u);
            let i = i.min(s.len() - 1);
            let a = s[i];
            if f > 0.0 { a + f * (s.get(i + 1).copied().unwrap_or(a) - a) } else { a }
        }
    }

    /// Recomputes the base light, scatter, global light and floor colour for the stored hour and month.
    /// `no_scatter` is render property 28; `texture_floor` is the tuning's floor factor.
    pub fn update_time_dependent_values(&mut self, no_scatter: bool, texture_floor: f32) {
        let u = self.time_of_day / 24.0;
        let v = (self.month.to_f32_lossy() + 0.5) / 12.0;
        self.base_light = self.base_light_at(u, v);
        let (sc, strength) = if no_scatter {
            (Vector3::default(), 0.0)
        } else {
            (self.scatter_color_at(u, v), self.scatter_strength_at(u))
        };
        self.scatter_color = sc;
        self.scatter_strength = strength;
        let base = self.base_light;
        let g = if self.tint_on {
            let a = self.tint_amount;
            let t = self.tint_color;
            self.scatter_color =
                Vector3 { x: (t.x - sc.x) * a + sc.x, y: (t.y - sc.y) * a + sc.y, z: (t.z - sc.z) * a + sc.z };
            Vector3 { x: a * (t.x - base.x) + base.x, y: a * (t.y - base.y) + base.y, z: (t.z - base.z) * a + base.z }
        } else {
            base
        };
        self.global_light = g;
        self.floor_color = Vector3 { x: texture_floor * g.x, y: g.y * texture_floor, z: texture_floor * g.z };
    }

    /// The texel of the environment colour map the direction `d` lands on, or `None` when a map is missing or the pixel is out of range.
    pub fn env_texel_color(&self, d: &Vector3) -> Option<Vector3> {
        let env = self.env_map.as_deref()?;
        let s = self.env_u.x * d.x + self.env_u.y * d.z;
        let t = self.env_v.x * d.x + self.env_v.y * d.z;
        let (w, h) = (env.width.cast_unsigned(), env.height.cast_unsigned());
        let x = (f64::from(w) * f64::midpoint(f64::from(s), 1.0)).to_f32_lossy();
        let i = fast_floor(x);
        let y = (f64::from(h) * f64::midpoint(f64::from(t), 1.0)).to_f32_lossy();
        let j = fast_floor(y);
        let i = if i < w { i } else { w.wrapping_sub(1) };
        let j = if j < h { j } else { h.wrapping_sub(1) };
        let map = self.env_color_map.as_deref()?;
        let i = i.min(map.width.max(1).cast_unsigned() - 1);
        let j = j.min(map.height.max(1).cast_unsigned() - 1);
        let &p = map.pixels.get(j.wrapping_mul(map.pitch.cast_unsigned()).wrapping_add(i) as usize)?;
        Some(Vector3 {
            x: f32::from(p.trunc::<u8>()) * INV_255,
            y: f32::from((p >> 8).trunc::<u8>()) * INV_255,
            z: f32::from((p >> 16).trunc::<u8>()) * INV_255,
        })
    }
}

impl Default for LightingState {
    fn default() -> Self {
        Self::blank()
    }
}

impl LightingManager {
    /// Creates a blank manager.
    pub fn blank() -> Self {
        Self {
            me: RefCell::new(Weak::new()),
            properties: RefCell::new(None),
            terrain_map: RefCell::new(None),
            terrain: RefCell::new(None),
            st: RefCell::new(LightingState::blank()),
        }
    }

    /// The object behind an Rc, with `me` set.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new(Self::blank());
        *rc.me.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    /// This as the message target (`me`) that the message server keys its notifications by.
    fn target(&self) -> Option<TargetRef> {
        self.me.borrow().upgrade().map(|r| r as TargetRef)
    }

    /// Reads the properties (`properties`) into the file-level statics, then the curves along the day, the global light and the
    /// sun vector.
    pub fn read_properties(&self) {
        let mut k = tuning();
        if let Some(h) = self.properties.borrow().clone() {
            let h = &*h;
            prop_f32(h, prop::TEXTURE_FLOOR, &mut k.texture_floor);
            prop_bool(h, prop::USE_ENVIRONMENT_MAP, &mut k.use_environment_map);
            prop_bool(h, prop::TEST_ENVIRONMENT_MAP, &mut k.test_environment_map);
            prop_f32(h, prop::TERRAIN_SHADOW_AMOUNT, &mut k.terrain_shadow_amount);
            prop_bool(h, prop::TEST_TERRAIN_SHADOWING, &mut k.test_terrain_shadowing);
            prop_vec3(h, prop::DAYTIME_LIGHT, &mut k.daytime_light);
            prop_vec3(h, prop::NIGHTTIME_LIGHT, &mut k.nighttime_light);
            prop_f32(h, prop::FLORA_TERRAIN_SHADOW_AMOUNT, &mut k.flora_terrain_shadow_amount);
            prop_f32(h, prop::MODEL_TERRAIN_SHADOW_AMOUNT, &mut k.model_terrain_shadow_amount);
            prop_f32(h, prop::AUTOMATA_TERRAIN_SHADOW_AMOUNT, &mut k.automata_terrain_shadow_amount);
            prop_vec3(h, prop::SCATTER_COLOR, &mut k.scatter_color);
            prop_f32(h, prop::SCATTER_STRENGTH, &mut k.scatter_strength);
            prop_f32(h, prop::LIGHTING_UPDATE_DELTA, &mut k.lighting_update_delta);
            prop_f32(h, prop::NIGHT_THRESHOLD, &mut k.night_threshold);
            prop_f32(h, prop::SHADOW_STRENGTH, &mut k.shadow_strength);
            prop_f32(h, prop::SHADOW_THRESHOLD, &mut k.shadow_threshold);
            prop_u32(h, prop::SHADOW_TEXTURE_ID, &mut k.shadow_texture_id);
            prop_vec2(h, prop::SHADOW_OFFSET, &mut k.shadow_offset);
            prop_f32(h, prop::SHADOW_SIZE, &mut k.shadow_size);
            prop_vec3(h, prop::SHADOW_COLOR, &mut k.shadow_color);
            prop_f32(h, prop::SUN_DIRECTION, &mut k.sun_direction);
            prop_f32(h, prop::SUN_PITCH, &mut k.sun_pitch);
            prop_f32(h, prop::HILL_SHADOW_STRENGTH, &mut k.hill_shadow_strength);
            prop_f32(h, prop::HILL_SHADOW_WARP, &mut k.hill_shadow_warp);
            prop_f32(h, prop::HILL_SHADOW_FADE_DEPTH, &mut k.hill_shadow_fade_depth);
            prop_f32(h, prop::NIGHT_SHADOW_FADE, &mut k.night_shadow_fade);
            set_tuning(k);
        }
        let day = k.daytime_light;
        let night = k.nighttime_light;
        self.st.borrow_mut().global_light = day;
        self.st.borrow_mut().base_light = day;
        let f = k.texture_floor;
        self.st.borrow_mut().floor_color = Vector3 { x: day.x * f, y: day.y * f, z: day.z * f };
        self.st.borrow_mut().scatter_strength = k.scatter_strength;
        {
            let mut st = self.st.borrow_mut();
            st.light_curve.clear();
            st.light_curve.extend_from_slice(&[night, night, day, day, day, day, night, night]);
            st.scatter_curve.clear();
            st.scatter_curve.extend_from_slice(&[0.0, k.scatter_strength, k.scatter_strength, 0.0]);
            st.scatter_color_curve.clear();
            st.scatter_color_curve.push(k.scatter_color);
        }
        // Degrees-to-radians factor, pi / 180.
        const DEG: f32 = 0.017_453_292;
        let (sp, cp) = sincosf(k.sun_pitch * DEG);
        let (sd, cd) = sincosf(DEG * k.sun_direction);
        self.st.borrow_mut().sun = Vector3 { x: sd * cp, y: -sp, z: -(cd * cp) };
    }

    /// Recomputes the lighting frame for `zoom` and `rotation`. The shadow direction (`shadow_direction`) takes the sun vector (`sun`).
    /// The base vectors ((2/3, 1/3, -2/3) and (-0.57735026, 0.57735026, 0.57735026)) are rotated along with the shadow direction by the rotate helper.
    /// The environment-map rows ((cos, -sin) and (sin, cos)) come from sincos of rot * -pi/2, computed in double and then rounded.
    /// A point (half the first grid size times -0.5, 0, half the second grid size times 0.5) and a vector (0, 0, -(`scatter_strength` / ((float)(1 << zoom) * second grid size))) are computed, both rotated.
    /// The point then gains (half the first grid size, 0, 0.5 times the second grid size).
    /// With a terrain map, the height-index steps for the rotation (x step, z step, and a 64-bit base) are computed.
    /// If hill shadows (`hill_shadows`) are on, the altitude lookup runs over (0, 0, grid size - 1, grid size - 1) starting at `heights` at the base index with steps (z step, x step), followed by `find_hill_shadows`.
    /// `zoom_rotation_ready` is set to 1.
    /// The six per-axis colours come from `get_model_color` for (1,0,0), (-1,0,0), (0,1,0), (0,1,0), (0,0,1) and (0,0,-1). The second entry repeats +y in place of -y.
    pub fn do_zoom_and_rotation_change(&self, zoom: i32, rotation: i32) {
        use crate::view_utilities::ViewUtilities;
        let to_array = |v: Vector3| [v.x, v.y, v.z];
        let from = |a: [f32; 3]| Vector3 { x: a[0], y: a[1], z: a[2] };
        {
            let mut st = self.st.borrow_mut();
            st.shadow_direction = st.sun;
            st.hill_shadow_light = Vector3 { x: 0.6666667, y: 0.33333334, z: -0.6666667 };
            st.fill_light_dir =
                Vector3 { x: -0.57735026, y: f32::from_bits(0x3f13_cd3a), z: f32::from_bits(0x3f13_cd3a) };
            let LightingState { fill_light_dir, hill_shadow_light, shadow_direction, .. } = &mut *st;
            for c in [fill_light_dir, hill_shadow_light, shadow_direction] {
                let mut a = to_array(*c);
                ViewUtilities::rotate_vector(&mut a, rotation);
                *c = from(a);
            }
        }
        // `cvtsi2sd; mulsd -1.5707963705062866; cvtsd2ss`.
        let (sin, cos) = sincosf((f64::from(rotation) * -1.5707963705062866).to_f32_lossy());
        self.st.borrow_mut().env_u = Vector2 { x: cos, y: -sin };
        self.st.borrow_mut().env_v = Vector2 { x: sin, y: cos };
        let sx = self.st.borrow().size_x;
        let sz = self.st.borrow().size_z;
        let k = self.st.borrow().scatter_strength / ((1i32.wrapping_shl(zoom.cast_unsigned())).to_f32_lossy() * sz);
        let mut a = [sx * -0.5, 0.0, sz * 0.5];
        let mut b = [0.0, 0.0, -k];
        ViewUtilities::rotate_vector(&mut a, rotation);
        ViewUtilities::rotate_vector(&mut b, rotation);
        let sx = self.st.borrow().size_x * 0.5;
        let sz = 0.5 * self.st.borrow().size_z;
        a[0] += sx;
        a[1] += 0.0;
        a[2] += sz;
        self.st.borrow_mut().haze_origin_and_dir = [a[0], a[1], a[2], b[0], b[1], b[2]];
        let tm = self.terrain_map.borrow().clone();
        if let Some(tm) = tm {
            let (vx, vz) = (self.st.borrow().verts_x, self.st.borrow().verts_z);
            if let Some((stride_x, stride_z, index_offset)) = hill_layout(rotation, vx, vz) {
                let mut st = self.st.borrow_mut();
                st.stride_x = stride_x;
                st.stride_z = stride_z;
                st.index_offset = index_offset;
            }
            if self.st.borrow().hill_shadows {
                let layout = {
                    let st = self.st.borrow();
                    (st.stride_x, st.stride_z, st.index_offset)
                };
                let dense = read_hill_altitudes(&*tm, vx, vz);
                scatter_hill_heights(&dense, vx, vz, layout, &mut self.st.borrow_mut().heights);
                self.find_hill_shadows();
            }
        }
        self.st.borrow_mut().zoom_rotation_ready = true;
        let dirs: [[u32; 3]; 6] = [
            [0x3f80_0000, 0, 0],
            [0xbf80_0000, 0x8000_0000, 0x8000_0000],
            [0, 0x3f80_0000, 0],
            [0, 0x3f80_0000, 0],
            [0, 0, 0x3f80_0000],
            [0x8000_0000, 0x8000_0000, 0xbf80_0000],
        ];
        let mut colors = self.st.borrow().axis_colors;
        for (i, d) in dirs.iter().enumerate() {
            let c = self.get_model_color(&Vector3 {
                x: f32::from_bits(d[0]),
                y: f32::from_bits(d[1]),
                z: f32::from_bits(d[2]),
            });
            colors[3 * i..3 * i + 3].copy_from_slice(&[c.x, c.y, c.z]);
            self.st.borrow_mut().axis_colors = colors;
        }
    }

    /// Sweeps the terrain rows with the crest of the shadow the sun casts, writes the shadow height of every vertex (`shadow_heights`), and keeps the rect that changed.
    pub fn find_hill_shadows(&self) {
        let mut st = self.st.borrow_mut();
        let (sun, cell_width, verts_x, verts_z) = (st.sun, st.cell_width, st.verts_x, st.verts_z);
        let layout = (st.stride_x, st.stride_z, st.index_offset);
        let LightingState { heights, shadow_heights: shadow, crest, .. } = &mut *st;
        if let Some(rect) =
            sweep_hill_shadows_in_layout(sun, cell_width, verts_x, verts_z, layout, heights, shadow, crest)
        {
            st.hill_rect = rect;
        }
    }

    /// Sets the light (`base_light`), scatter colour (`scatter_color`) and strength (`scatter_strength`) for the hour and month, taken from the maps
    /// when loaded or from the curves.
    /// Then applies the tint into the global light (`global_light`) and the floor colour (`floor_color`).
    pub fn set_time_dependent_lighting_values(&self) {
        // The only external call comes first, so no state borrow is alive across it.
        let rp = ctx().render_properties();
        let no_scatter = rp.bool_value(28);
        let floor = tuning().texture_floor;
        self.st.borrow_mut().update_time_dependent_values(no_scatter, floor);
    }

    /// With the environment map on and loaded, returns the texel of the colour map (`env_map`) that the direction lands on, using the map's size.
    /// Otherwise returns the colour from `get_color_vector` for the direction.
    pub fn get_model_color(&self, d: &Vector3) -> Vector3 {
        if tuning().use_environment_map
            && let Some(c) = self.st.borrow().env_texel_color(d)
        {
            return c;
        }
        LightingManagerInterface::get_color_vector(self, d)
    }
}

/// Reads the (zoom, rotation) pair a `PostViewZoom` message points at; `None` for a null pointer.
fn read_i32_pair(p: *const i32) -> Option<(i32, i32)> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the sender (SendPostViewChangeMessage) puts a pointer to its two adjacent ints in Void2 and sends the
    // message synchronously, so the pointee outlives this call; null is rejected above, and `read_unaligned` of a
    // `[i32; 2]` needs no alignment (every bit pattern is a valid pair of ints).
    let [zoom, rot] = unsafe { p.cast::<[i32; 2]>().read_unaligned() };
    Some((zoom, rot))
}

/// Reads three consecutive native-endian `f32` at `p`; `p` may be unaligned.
/// The caller of the legacy interface guarantees `p` points at a normal of three floats.
fn read_vec3_at(p: *const u8) -> Vector3 {
    // SAFETY: the vertex-colour entry points receive `count` normals of twelve bytes at the caller's stride and
    // check the pointer for null before the first read; a `[u8; 12]` has alignment 1, so `read_unaligned` is
    // sound for any address, and every bit pattern is a valid `[u8; 12]`.
    let b = unsafe { p.cast::<[u8; 12]>().read_unaligned() };
    let f = |o: usize| f32::from_ne_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    Vector3 { x: f(0), y: f(4), z: f(8) }
}

/// Writes `bytes` at `p` (one colour record of the legacy interface).
fn write_bytes_at<const N: usize>(p: *mut u8, bytes: [u8; N]) {
    // SAFETY: the caller sized the output for `count` records of at least `N` bytes at its stride and the entry
    // points check the pointer for null; a `[u8; N]` source cannot overlap the caller's buffer (it is a local
    // array) and byte writes need no alignment.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, N) };
}

/// Converts a unit value to a byte: the float bits of `v + 49152.0` minus 0x47400000 give `v * 256` in the low bits, then `n - (n >> 8)`, truncated.
fn unit_to_byte(v: f32) -> u8 {
    let n = (v + 49152.0).to_bits().wrapping_sub(0x4740_0000);
    n.wrapping_sub(n >> 8).trunc::<u8>()
}

impl Object for LightingManager {
    // Answers queries for the generic unknown interface and for the lighting-manager interface, and for the message target id 0x452294aa. The typed query does not add a reference, since the `Rc` is the reference.
    framework::interfaces! { LightingManager {
        dyn Object,
        dyn LightingManagerInterface,
        dyn MessageTarget2Interface,
    } }
    // Add and release increment and decrement the reference count. Release deletes the object when the count drops below 2, which is the drop of the last `Rc`.
    // There is no last-release action, and nothing reads the count: the `Rc` does the counting.
}

impl MessageTarget2Interface for LightingManager {
    /// Message entry point; see [`LightingManager::do_message_impl`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl LightingManagerInterface for LightingManager {
    /// Hill shadows (`hill_shadows`) are on when render property int 12 is above 1.
    /// The lighting exemplar (type 0x6534284a, group 0xa9189cf0, instance 1) is fetched from the resource manager by id 0xa52160f5 and supplies the properties (`properties`).
    /// The properties are kept when the resource is missing. Then `read_properties` runs.
    /// Loads the four colour maps 0x917660c..f, or two test patterns when kTestEnvironmentMap is set. Sets `darkest_light` to the smallest byte 0 of the light map's pixels divided by 255, which is 1.0 with no pixels and untouched without the map.
    /// Registers the seven notifications with the message server when it is set, sets `initialized` to 1, and releases the exemplar.
    fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return false;
        }
        let rp = ctx().render_properties();
        self.st.borrow_mut().hill_shadows = rp.int_value(12) > 1;
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0xa918_9cf0, instance_id: 1 };
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM is null (the original does not check)");
        let exemplar = ::av_res::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key);
        if let Some(ex) = &exemplar {
            // The exemplar's property holder (`as_isc_property_holder`) is taken in, and the old
            // one is released (the Rc).
            *self.properties.borrow_mut() = ex.as_isc_property_holder();
        }
        self.read_properties();
        if tuning().test_environment_map {
            self.st.borrow_mut().env_map = Some(make_test_pattern());
            self.st.borrow_mut().env_color_map = Some(make_test_pattern());
        } else {
            // The maps are decoded first (resource lookups), then stored under one borrow.
            let maps = [0x0917_660c, 0x0917_660d, 0x0917_660e, 0x0917_660f].map(create_color_map);
            let [env_map, env_color_map, light_map, scatter_map] = maps;
            let mut st = self.st.borrow_mut();
            st.env_map = env_map;
            st.env_color_map = env_color_map;
            st.light_map = light_map;
            st.scatter_map = scatter_map;
            if let Some(darkest) = st.light_map.as_deref().map(|img| darkest_byte0(&img.pixels)) {
                st.darkest_light = darkest;
            }
        }
        if let Some(ms2) = ms2()
            && let Some(t) = self.target()
        {
            for m in LIGHTING_MESSAGES {
                ms2.add_notification(&t, m);
            }
        }
        self.st.borrow_mut().initialized = true;
        // The exemplar's Release (the end of Init) is the drop of `exemplar`.
        true
    }
    /// Unregisters the seven notifications from the message server, releases the properties (`properties`) and terrain map (`terrain_map`), and frees the four colour maps. The
    /// terrain (`terrain`) stays.
    fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if let Some(ms2) = ms2()
            && let Some(t) = self.target()
        {
            for m in LIGHTING_MESSAGES {
                ms2.remove_notification(&t, m);
            }
        }
        self.st.borrow_mut().zoom_rotation_ready = false;
        // The handles are taken out first so their drop runs with no borrow held.
        let properties = self.properties.borrow_mut().take();
        let terrain_map = self.terrain_map.borrow_mut().take();
        drop((properties, terrain_map));
        {
            let mut st = self.st.borrow_mut();
            st.env_map = None;
            st.env_color_map = None;
            st.light_map = None;
            st.scatter_map = None;
            st.initialized = false;
        }
        true
    }
    /// Returns the time of day (`time_of_day`).
    fn get_time_of_day(&self) -> f32 {
        self.st.borrow().time_of_day
    }
    /// Sets the time of day; see [`LightingManager::set_time_of_day_impl`].
    fn set_time_of_day(&self, time_of_day: f32) -> bool {
        self.set_time_of_day_impl(time_of_day)
    }
    /// Turns the tint on, calls `set_time_of_day` with the stored time (`time_of_day`), and, if that changed anything, forces a full redraw on
    /// the renderer.
    fn set_lighting_tint(&self, color: &Vector3, amount: f32) {
        self.st.borrow_mut().tint_on = true;
        self.st.borrow_mut().tint_color = *color;
        self.st.borrow_mut().tint_amount = amount;
        let time = self.st.borrow().time_of_day;
        if LightingManagerInterface::set_time_of_day(self, time) {
            force_full_redraw();
        }
    }
    /// Turns the tint off, then runs the same tail as `set_lighting_tint`.
    fn reset_lighting_tint(&self) {
        self.st.borrow_mut().tint_on = false;
        let time = self.st.borrow().time_of_day;
        if LightingManagerInterface::set_time_of_day(self, time) {
            force_full_redraw();
        }
    }
    /// Returns the night flag (`night`).
    fn is_night(&self) -> bool {
        self.st.borrow().night
    }
    /// Copies the global light (`global_light`) into the output.
    fn get_global_light(&self, out_light: &mut Vector3) {
        *out_light = self.st.borrow().global_light;
    }
    /// Model lighting; see [`LightingManager::get_model_light_impl`].
    fn get_model_light(
        &self,
        model_instance: Option<&Rc<dyn ModelInstanceInterface>>,
        out_light: &mut Vector3,
    ) -> bool {
        self.get_model_light_impl(
            &**model_instance.expect("cIS3DModelInstance* (the original does not check)"),
            out_light,
        )
    }
    /// Computes the terrain normal at the clamped point. Under a hill shadow the normal is bent toward
    /// the first base vector (2/3, 1/3, -2/3).
    /// Returns the colour from `get_color_vector` for that normal, raised by 1 - kTerrainShadowAmount.
    fn get_terrain_lighting(&self, point: &Vector3, out_red: &mut u8, out_green: &mut u8, out_blue: &mut u8) {
        let mut n = Vector3::default();
        let x = point.x;
        let z = point.z;
        let mx = (f64::from(self.st.borrow().size_x) + -0.001).to_f32_lossy();
        let cx = if x < 0.0 {
            0.0
        } else if mx < x {
            mx
        } else {
            x
        };
        let mz = (f64::from(self.st.borrow().size_z) + -0.001).to_f32_lossy();
        let cz = if z < 0.0 {
            0.0
        } else if mz < z {
            mz
        } else {
            z
        };
        let tm = self.terrain_map.borrow().clone().expect("+0x20 (the original calls it without a check)");
        tm.get_lerped_normal(cx, cz, &mut n);
        if self.st.borrow().hill_shadows {
            let k = self.st.borrow().inv_cell_width;
            let i = fast_floor(k * cx);
            let j = fast_floor(k * cz);
            let idx = j
                .wrapping_mul(self.st.borrow().stride_z)
                .wrapping_add(self.st.borrow().index_offset.wrapping_add(i.wrapping_mul(self.st.borrow().stride_x)));
            let d = self.st.borrow().shadow_heights.get(idx as usize).map_or(0.0, |h| *h - point.y);
            if d > 0.0 {
                let s = (f64::from(d * tuning().hill_shadow_strength) * 0.01).to_f32_lossy();
                let l = self.st.borrow().hill_shadow_light;
                let mut y = s * l.y + n.y;
                let mut zz = n.z + l.z * s;
                let mut xx = n.x + l.x * s;
                let len2 = zz * zz + (y * y + xx * xx);
                if len2 > 0.0 {
                    let inv = 1.0 / len2.sqrt();
                    xx *= inv;
                    y *= inv;
                    zz *= inv;
                }
                n = Vector3 { x: xx, y, z: zz };
            }
        }
        let c = LightingManagerInterface::get_color_vector(self, &n);
        let amb = 1.0 - tuning().terrain_shadow_amount;
        *out_red = unit_to_byte((1.0 - c.x) * amb + c.x);
        *out_green = unit_to_byte((1.0 - c.y) * amb + c.y);
        *out_blue = unit_to_byte((1.0 - c.z) * amb + c.z);
    }
    /// Returns the shadow direction (`shadow_direction`).
    fn get_shadow_direction(&self) -> Vector3 {
        self.st.borrow().shadow_direction
    }
    /// Outputs the shadow strength, shadow threshold and shadow colour constants (kShadowStrength, kShadowThreshold, kShadowColor).
    fn get_shadow_params(&self, out_strength: &mut f32, out_threshold: &mut f32, out_color: &mut Vector3) {
        let k = tuning();
        *out_strength = k.shadow_strength;
        *out_threshold = k.shadow_threshold;
        *out_color = k.shadow_color;
    }
    /// Returns 0 under a hill shadow deeper than kHillShadowFadeDepth. Otherwise returns 1 - kNightShadowFade * `night_factor`, faded by the depth when
    /// in a shadow.
    /// In the deep-shadow case the result is f194 * x, and the fade is kept as the compiled logic has it.
    fn get_shadow_strength_from_location(&self, location: &Vector2) -> f32 {
        let t = tuning();
        if !self.st.borrow().hill_shadows {
            return 1.0 - t.night_shadow_fade * self.st.borrow().night_factor;
        }
        let k = self.st.borrow().inv_cell_width;
        let j = fast_floor(k * location.y);
        let i = fast_floor(k * location.x);
        // This exists only in Avenue: a shadow on a neighbouring city's tile (its terrain frame installed) lies in the
        // tile's own coordinates and reads the hill shadows of the tile's own terrain.
        let d = if let Some((_, grid)) = self.tile_terrain_frame() {
            grid.map_or(0.0, |g| g.shadow_above(i, j))
        } else {
            let idx = j
                .wrapping_mul(self.st.borrow().stride_z)
                .wrapping_add(self.st.borrow().index_offset)
                .wrapping_add(i.wrapping_mul(self.st.borrow().stride_x)) as usize;
            match (self.st.borrow().shadow_heights.get(idx), self.st.borrow().heights.get(idx)) {
                (Some(s), Some(h)) => *s - *h,
                _ => 0.0,
            }
        };
        let fade = t.hill_shadow_fade_depth;
        if d > fade {
            return 0.0;
        }
        let s = 1.0 - t.night_shadow_fade * self.st.borrow().night_factor;
        if d > 0.0 { s * (1.0 - d / fade) } else { s }
    }
    /// Fills the decal shadow parameters from the file-level statics, then overrides them with the holder's own values where it has them.
    fn get_decal_shadow_params(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        out_texture_id: &mut u32,
        out_strength: &mut f32,
        out_threshold: &mut f32,
        out_size: &mut f32,
        out_offset: &mut Vector2,
        out_color: &mut Vector3,
    ) {
        let k = tuning();
        *out_texture_id = k.shadow_texture_id;
        *out_strength = k.shadow_strength;
        *out_threshold = k.shadow_threshold;
        *out_size = k.shadow_size;
        *out_offset = k.shadow_offset;
        *out_color = k.shadow_color;
        let Some(h) = property_holder else { return };
        let h = &**h;
        prop_u32(h, prop::SHADOW_TEXTURE_ID, out_texture_id);
        prop_f32(h, prop::SHADOW_STRENGTH, out_strength);
        prop_f32(h, prop::SHADOW_THRESHOLD, out_threshold);
        prop_f32(h, prop::SHADOW_SIZE, out_size);
        prop_vec2(h, prop::SHADOW_OFFSET, out_offset);
        prop_vec3(h, prop::SHADOW_COLOR, out_color);
    }
    /// Fits the shadow texture coordinates of the `a0` points (positions `a1`, coordinates `a2`) against their position in the plane across the shadow ray. Writes the result to `a4` as a 4x4 projection in `a3`'s local space. Returns false, leaving `a4` untouched, when the fit is degenerate.
    /// Computed in f32, in this order:
    /// 1. `inv` is the inverse of `a3`: the rotation is transposed when kind & 4, and the translation `-t` is taken into that frame. With kind & 2 the scale is `1/s` and the translation is multiplied by `1/s`.
    /// 2. The shadow direction (`get_shadow_direction`) is brought into local space using `inv`'s rotation only, then aligned to the Z axis with Y up, giving `L`.
    /// 3. Per point, `u = L0*px + L1*py + L2*pz` and `v = L3*px + L4*py + L5*pz`. The sums of u, v, uu, uv, vv, 1, and of s, t, us, vs, ut, vt are accumulated.
    /// 4. The determinant of the 3x3 normal matrix must be at least 0.01 (compared in double; NaN passes). Below that the function returns false. Otherwise the adjugate scaled by 1/det, times the right-hand sides, gives the plane coefficients A, B, C (for s) and D, E, F (for t).
    /// 5. The transform with rows (A*L0 + B*L3, ...), (D*L0 + E*L3, ...), (0,0,1), translation (C, F, 0) and scale 1 is multiplied by `inv`. It is then written to `a4` transposed: column i is row i of the rotation, times the scale when kind & 2. The translation goes in the last row and the last column is (0, 0, 0, 1). Returns true.
    ///    With `a0 > 0` the coordinates `a2` are read unconditionally, so a null `a2` panics here.
    fn calc_shadow_projection(
        &self,
        count: i32,
        positions: &[Vector3],
        tex_coords: Option<&[Vector2]>,
        transform: &Transform,
        out_matrix: &mut Matrix4,
    ) -> bool {
        // 1. The inverse of a3 (the stack Transform at -0x60).
        let m = transform.rot.rows;
        let kind = transform.flags;
        let mut inv = Transform { generation: 0, flags: kind, rot: transform.rot, trans_scale: transform.trans_scale };
        let (ntx, nty, ntz) = (-transform.trans_scale[0], -transform.trans_scale[1], -transform.trans_scale[2]);
        let mut t = [ntx, nty, ntz];
        if kind & 4 != 0 {
            inv.rot.rows = [
                Vector3::new(m[0].x, m[1].x, m[2].x),
                Vector3::new(m[0].y, m[1].y, m[2].y),
                Vector3::new(m[0].z, m[1].z, m[2].z),
            ];
            t = [
                (m[0].x * ntx + m[1].x * nty) + m[2].x * ntz,
                (m[0].y * ntx + m[1].y * nty) + m[2].y * ntz,
                (m[0].z * ntx + m[1].z * nty) + m[2].z * ntz,
            ];
        }
        if kind & 2 != 0 {
            let r = 1.0f32 / transform.trans_scale[3];
            inv.trans_scale[3] = r;
            t = [t[0] * r, t[1] * r, t[2] * r];
        }
        inv.trans_scale[0] = t[0];
        inv.trans_scale[1] = t[1];
        inv.trans_scale[2] = t[2];
        inv.generation = 1;
        // 2. The shadow direction in local space and the frame across it.
        let d = LightingManagerInterface::get_shadow_direction(self);
        let n = inv.rot.rows;
        let nx = -d.x;
        let ld = [
            (n[0].x * nx - n[0].y * d.y) - n[0].z * d.z,
            (n[1].x * nx - n[1].y * d.y) - n[1].z * d.z,
            (n[2].x * nx - n[2].y * d.y) - n[2].z * d.z,
        ];
        let l = av_scene3d::utilities::align_dir_to_z_with_y_up(&ld);
        // 3. The sums.
        let (mut su, mut sv, mut suu, mut suv, mut svv, mut sn) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut sx, mut sy, mut sux, mut svx, mut suy, mut svy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        if count != 0 {
            let uv = tex_coords.expect("CalcShadowProjection: null texture coordinates (the original crashes)");
            for i in 0..count.cast_unsigned() as usize {
                let p = positions[i];
                let u = l[2] * p.z + (l[1] * p.y + p.x * l[0]);
                let v = l[5] * p.z + (l[4] * p.y + p.x * l[3]);
                let (s, tt) = (uv[i].x, uv[i].y);
                suv += u * v;
                su += u;
                suu += u * u;
                svv += v * v;
                sv += v;
                sn += 1.0;
                sux += u * s;
                sx += s;
                svx += s * v;
                suy += u * tt;
                svy += v * tt;
                sy += tt;
            }
        }
        // 4. The normal equations.
        let c115 = sv * su - suv * sn;
        let c119 = svv * sn - sv * sv;
        let c120 = suv * sv - su * svv;
        let det = (suu * c119 + suv * c115) + su * c120;
        if f64::from(det) < 0.01 {
            return false;
        }
        let c126 = suu * svv - suv * suv;
        let c127 = suv * su - suu * sv;
        let c128 = sv * suv - svv * su;
        let c129 = suv * su - suu * sv;
        let c131 = suu * sn - su * su;
        let c132 = su * sv - suv * sn;
        let r = 1.0f32 / det;
        let (k0, k1, k2) = (c119 * r, c132 * r, c128 * r);
        let (k3, k4, k5) = (c115 * r, c131 * r, c127 * r);
        let (k6, k7, k8) = (c120 * r, c129 * r, r * c126);
        let ca = (sux * k0 + svx * k1) + sx * k2;
        let cb = (sux * k3 + svx * k4) + sx * k5;
        let cc = (sux * k6 + svx * k7) + sx * k8;
        let cd = (k0 * suy + k1 * svy) + k2 * sy;
        let ce = (k3 * suy + k4 * svy) + k5 * sy;
        let cf = (k6 * suy + k7 * svy) + k8 * sy;
        // 5. The projection, back through the inverse.
        let mut p = Transform {
            generation: 0,
            flags: 5,
            rot: Matrix3 {
                rows: [
                    Vector3::new(l[3] * cb + l[0] * ca, l[4] * cb + l[1] * ca, l[5] * cb + l[2] * ca),
                    Vector3::new(l[3] * ce + l[0] * cd, l[4] * ce + l[1] * cd, l[5] * ce + l[2] * cd),
                    Vector3::new(0.0, 0.0, 1.0),
                ],
            },
            trans_scale: [cc, cf, 0.0, 1.0],
        };
        p.mul_assign(&inv);
        let q = p.rot.rows;
        let col = |a: f32, b: f32, c: f32| [a, b, c, 0.0];
        if p.flags & 2 == 0 {
            out_matrix.m[0] = col(q[0].x, q[1].x, q[2].x);
            out_matrix.m[1] = col(q[0].y, q[1].y, q[2].y);
            out_matrix.m[2] = col(q[0].z, q[1].z, q[2].z);
        } else {
            let s = p.trans_scale[3];
            out_matrix.m[0] = col(q[0].x * s, q[1].x * s, q[2].x * s);
            out_matrix.m[1] = col(q[0].y * s, q[1].y * s, q[2].y * s);
            out_matrix.m[2] = col(q[0].z * s, q[1].z * s, q[2].z * s);
        }
        out_matrix.m[3] = [p.trans_scale[0], p.trans_scale[1], p.trans_scale[2], 1.0];
        true
    }
    /// Gives the box's terrain cells: the floor of the min corner and the ceiling of the max, clamped to the map's width and height, and all zero
    /// when off the map.
    /// Grows the rect cell by cell along the shadow direction (`shadow_direction`) while the shadow ray from the box top stays above the terrain
    /// (`heights`).
    /// The int and the points are not read. Always returns true.
    fn calc_shadow_terrain_rect(
        &self,
        count: i32,
        points: Option<&[Vector3]>,
        bounding_box: &BoundingBox,
        out_rect: &mut IntRect,
    ) -> bool {
        let _ = (count, points);
        let r = self.shadow_terrain_rect(bounding_box);
        *out_rect = IntRect { left: r[0], top: r[1], right: r[2], bottom: r[3] };
        true
    }
    /// Returns `get_color_vector` of the up vector (0, 1, 0).
    fn get_color(&self) -> Vector3 {
        LightingManagerInterface::get_color_vector(self, &UP)
    }
    /// Returns the texel of the environment map (`env_map`) that the direction lands on when kUseEnvironmentMap is set.
    /// Otherwise returns 0.05, plus the light of the second base vector (0.8 on blue), plus the light of the first base vector (0,
    /// 0.1, 0.5). Each channel is capped at 1.
    fn get_color_vector(&self, normal_vector: &Vector3) -> Vector3 {
        let d = *normal_vector;
        let st = self.st.borrow();
        let (eu, ev) = (st.env_u, st.env_v);
        let s = eu.y * d.z + eu.x * d.x;
        let t = ev.y * d.z + ev.x * d.x;
        let (mut x, mut y, mut z);
        // The environment texel, when the map is on, loaded and the pixel is inside it.
        let texel = st.env_map.as_deref().filter(|_| tuning().use_environment_map).and_then(|env| {
            let (w, h) = (env.width.cast_unsigned(), env.height.cast_unsigned());
            let fx = (f64::from(w) * f64::midpoint(f64::from(s), 1.0)).to_f32_lossy();
            let i = fast_floor(fx);
            let fy = (f64::from(h) * f64::midpoint(f64::from(t), 1.0)).to_f32_lossy();
            let j = fast_floor(fy);
            let i = if i < w { i } else { w.wrapping_sub(1) };
            let j = if j < h { j } else { h.wrapping_sub(1) };
            env.pixels.get(j.wrapping_mul(env.pitch.cast_unsigned()).wrapping_add(i) as usize).copied()
        });
        match texel {
            Some(p) => {
                x = f32::from(p.trunc::<u8>()) * INV_255;
                y = f32::from((p >> 8).trunc::<u8>()) * INV_255;
                z = f32::from((p >> 16).trunc::<u8>()) * INV_255;
            }
            _ => {
                let a = st.fill_light_dir;
                let v = a.z * t + (a.y * d.y + a.x * s);
                if v > 0.0 {
                    x = v + 0.05;
                    y = x;
                    z = 0.8 * v + 0.05;
                } else {
                    (x, y, z) = (0.05, 0.05, 0.05);
                }
                let l = st.hill_shadow_light;
                let w = l.z * t + (d.y * l.y + s * l.x);
                if w > 0.0 {
                    let x0 = x;
                    x = mul_zero_x86(w) + x0;
                    y = x0 + 0.1 * w;
                    z += w * 0.5;
                }
            }
        }
        if x > 1.0 {
            x = 1.0;
        }
        if y > 1.0 {
            y = 1.0;
        }
        if z > 1.0 {
            z = 1.0;
        }
        Vector3 { x, y, z }
    }
    /// Takes the normal as the first argument and the position as the second.
    /// (`get_color_vector_normal_rgb` takes them in the other order.) Under a hill shadow the
    /// normal bends toward the first base vector. Then returns `get_color_vector` of the normal.
    fn get_color_vector_normal(&self, normal: &Vector3, position: &Vector3) -> Vector3 {
        let n = self.hill_normal(position, normal);
        LightingManagerInterface::get_color_vector(self, &n)
    }
    /// Writes the colour of the up vector as bytes.
    fn get_color_rgb(&self, out_red: &mut u8, out_green: &mut u8, out_blue: &mut u8) {
        LightingManagerInterface::get_color_vector_rgb(self, &UP, out_red, out_green, out_blue);
    }
    /// Writes `get_color_vector` of the direction as bytes.
    fn get_color_vector_rgb(&self, direction: &Vector3, out_red: &mut u8, out_green: &mut u8, out_blue: &mut u8) {
        let c = LightingManagerInterface::get_color_vector(self, direction);
        *out_red = unit_to_byte(c.x);
        *out_green = unit_to_byte(c.y);
        *out_blue = unit_to_byte(c.z);
    }
    /// Takes the position first and the normal second. Applies the hill-shadow bend, then writes `get_color_vector` as bytes.
    fn get_color_vector_normal_rgb(
        &self,
        position: &Vector3,
        normal: &Vector3,
        out_red: &mut u8,
        out_green: &mut u8,
        out_blue: &mut u8,
    ) {
        let n = self.hill_normal(position, normal);
        let c = LightingManagerInterface::get_color_vector(self, &n);
        *out_red = unit_to_byte(c.x);
        *out_green = unit_to_byte(c.y);
        *out_blue = unit_to_byte(c.z);
    }
    /// Takes the position, then the normal. The hill shadow depth is computed as `shadow - (y - (y -
    /// height))`.
    /// The colour from `get_color_vector` is scaled by the haze factor 1 - dot(pos - haze point, haze
    /// vector)^2.
    fn get_terrain_color(
        &self,
        position: &Vector3,
        normal: &Vector3,
        out_red: &mut u8,
        out_green: &mut u8,
        out_blue: &mut u8,
    ) {
        let p = *position;
        let mut n = *normal;
        if self.st.borrow().hill_shadows {
            let idx = self.hill_index(p.x, p.z);
            let d = self.st.borrow().shadow_depth_over_terrain(idx, p.y);
            if d > 0.0 {
                n = self.bend_normal(d, &n);
            }
        }
        let k = 1.0 - self.haze(&p);
        let c = LightingManagerInterface::get_color_vector(self, &n);
        *out_red = unit_to_byte(c.x * k);
        *out_green = unit_to_byte(c.y * k);
        *out_blue = unit_to_byte(k * c.z);
    }
    /// Returns the floor colour (`floor_color`) times `get_color_vector` of the normal, plus the scatter colour
    /// (`scatter_color`) times the haze.
    fn get_terrain_color_floor(
        &self,
        position: &Vector3,
        normal: &Vector3,
        out_red: &mut u8,
        out_green: &mut u8,
        out_blue: &mut u8,
    ) {
        let q = self.haze(position);
        let sc = self.st.borrow().scatter_color;
        let (sx, sy, sz) = (sc.x * q, sc.y * q, q * sc.z);
        let c = LightingManagerInterface::get_color_vector(self, normal);
        let f = self.st.borrow().floor_color;
        *out_red = unit_to_byte(f.x * c.x + sx);
        *out_green = unit_to_byte(f.y * c.y + sy);
        *out_blue = unit_to_byte(f.z * c.z + sz);
    }
    /// Takes each normal (read at byte stride `a2`) through the matrix. Then mixes in the six axis colours, choosing the plus or minus side by each component's sign, capped at 1.
    /// Writes bytes 0..2 of each output colour (byte stride `a4`). Byte 3 is 0xff.
    fn get_vertex_colors(
        &self,
        count: i32,
        normals: *const Vector3,
        normal_stride: i32,
        out_colors: *mut ColorARGB8,
        color_stride: i32,
        matrix: &Matrix3,
    ) {
        let t = self.st.borrow().axis_colors;
        let r = &matrix.rows;
        let m = [r[0].x, r[0].y, r[0].z, r[1].x, r[1].y, r[1].z, r[2].x, r[2].y, r[2].z];
        if normals.is_null() || out_colors.is_null() {
            return;
        }
        let mut src = normals.cast::<u8>();
        let mut dst = out_colors.cast::<u8>();
        for _ in 0..count.max(0) {
            let Vector3 { x: vx, y: vy, z: vz } = read_vec3_at(src);
            let a = m[2] * vz + (m[0] * vx + m[1] * vy);
            let b = m[5] * vz + (m[4] * vy + m[3] * vx);
            let c = (m[7] * vy + m[6] * vx) + vz * m[8];
            let (mut cr, mut cg, mut cb) =
                if a >= 0.0 { (t[0] * a, t[1] * a, t[2] * a) } else { (-t[3] * a, -t[4] * a, -t[5] * a) };
            if b >= 0.0 {
                cr += t[6] * b;
                cg += t[7] * b;
                cb += b * t[8];
            } else {
                cr -= t[9] * b;
                cg -= t[10] * b;
                cb -= b * t[11];
            }
            if c >= 0.0 {
                cr += t[12] * c;
                cg += t[13] * c;
                cb += c * t[14];
            } else {
                cr -= t[15] * c;
                cg -= t[16] * c;
                cb -= c * t[17];
            }
            let cap = |v: f32| if 1.0 < v { 1.0 } else { v };
            write_bytes_at(dst, [unit_to_byte(cap(cr)), unit_to_byte(cap(cg)), unit_to_byte(cap(cb)), 0xff]);
            // Wrapping steps: the cursors are dereferenced only on the next record the caller sized for.
            src = src.wrapping_offset(normal_stride as isize);
            dst = dst.wrapping_offset(color_stride as isize);
        }
    }
    /// Writes `a2` vertices along x starting at cell (x = a1, z = a0), six bytes each with stride a6: the lit colour and the floor colour. With hill shadows, the lit colour is scaled by 1 - haze (the vertex at height 0) and the floor gets the scatter. The x coordinate advances by 0x190 per vertex.
    fn get_terrain_vertex_colors(
        &self,
        cell_z: i32,
        start_x: i32,
        count: i32,
        normals: *const Vector3,
        normal_stride: i32,
        out_colors: *mut u8,
        color_stride: i32,
    ) {
        if normals.is_null() || out_colors.is_null() {
            return;
        }
        let mut src = normals.cast::<u8>();
        let mut dst = out_colors;
        let read = read_vec3_at;
        let f = self.st.borrow().floor_color;
        if !self.st.borrow().hill_shadows {
            for _ in 0..count.max(0) {
                let c = LightingManagerInterface::get_color_vector(self, &read(src));
                write_bytes_at(
                    dst,
                    [
                        unit_to_byte(c.x),
                        unit_to_byte(c.y),
                        unit_to_byte(c.z),
                        unit_to_byte(c.x * f.x),
                        unit_to_byte(c.y * f.y),
                        unit_to_byte(c.z * f.z),
                    ],
                );
                src = src.wrapping_offset(normal_stride as isize);
                dst = dst.wrapping_offset(color_stride as isize);
            }
            return;
        }
        if let Some((frame, grid)) = self.tile_terrain_frame() {
            self.tile_terrain_vertex_colors(
                &frame,
                grid.as_deref(),
                cell_z,
                start_x,
                count,
                normals,
                normal_stride,
                out_colors,
                color_stride,
            );
            return;
        }
        let cw = self.st.borrow().cell_width;
        let zc = cell_z.to_f32_lossy() * cw;
        let mut xc = start_x.to_f32_lossy() * cw;
        let mut cell_x = start_x.cast_unsigned();
        let sc = self.st.borrow().scatter_color;
        for _ in 0..count.max(0) {
            let q = self.haze(&Vector3 { x: xc, y: 0.0, z: zc });
            let d = {
                let st = self.st.borrow();
                let idx = st
                    .stride_x
                    .wrapping_mul(cell_x)
                    .wrapping_add(st.index_offset)
                    .wrapping_add(st.stride_z.wrapping_mul(cell_z.cast_unsigned())) as usize;
                st.shadow_height_above_terrain(idx)
            };
            let mut n = read(src);
            if d > 0.0 {
                n = self.bend_normal(d, &n);
            }
            let c = LightingManagerInterface::get_color_vector(self, &n);
            let k = 1.0 - q;
            write_bytes_at(
                dst,
                [
                    unit_to_byte(k * c.x),
                    unit_to_byte(k * c.y),
                    unit_to_byte(k * c.z),
                    unit_to_byte(c.x * f.x + sc.x * q),
                    unit_to_byte(c.y * f.y + sc.y * q),
                    unit_to_byte(c.z * f.z + q * sc.z),
                ],
            );
            src = src.wrapping_offset(normal_stride as isize);
            dst = dst.wrapping_offset(color_stride as isize);
            xc += cw;
            cell_x = cell_x.wrapping_add(1);
        }
    }
}

impl LightingManager {
    /// Computes the terrain rectangle (x0, z0, x1, z1) shadowed by the sun. The four sun quadrants are (+x +z), (+x -z), (-x +z) and (-x -z).
    pub fn shadow_terrain_rect(&self, b: &BoundingBox) -> [i32; 4] {
        let k = self.st.borrow().inv_cell_width;
        let (min_x, min_z, max_x, max_z, max_y) = (b.min.x, b.min.z, b.max.x, b.max.z, b.max.y);
        let mut i0 = fast_floor(k * min_x).cast_signed();
        let mut j0 = fast_floor(k * min_z).cast_signed();
        let mut i1 = fast_ceil(k * max_x).cast_signed();
        let mut j1 = fast_ceil(k * max_z).cast_signed();
        let (cxf, czf) = (self.st.borrow().cells_x, self.st.borrow().cells_z);
        let (cx, cz) = (cvttss2si(cxf), cvttss2si(czf));
        if i0 <= cx && i1 >= 0 && j0 <= cz && j1 >= 0 {
            if i0 < 0 {
                i0 = 0;
            }
            if j0 < 0 {
                j0 = 0;
            }
            if i1 > cx {
                i1 = cx;
            }
            if j1 > cz {
                j1 = cz;
            }
        } else {
            (i0, j0, i1, j1) = (0, 0, 0, 0);
        }
        let sd = self.st.borrow().shadow_direction;
        let vx = sd.y / sd.x;
        let vz = sd.y / sd.z;
        let cw = self.st.borrow().cell_width;
        let st = self.st.borrow();
        let heights = &st.heights;
        let (sx, sz, off) = (st.stride_x, st.stride_z, st.index_offset);
        let at = |i: i32, j: i32| {
            (j.cast_unsigned()).wrapping_mul(sz).wrapping_add(off).wrapping_add((i.cast_unsigned()).wrapping_mul(sx))
        };
        // Off the grid nothing is above the terrain (an unsized grid ends the walk at once).
        let hgt = |idx: u32| heights.get(idx as usize).copied().unwrap_or(f32::INFINITY);
        // Grows `c` (+1 per cell, index += stride) while h is above the terrain and below `lim`.
        let grow = |c: &mut i32, h: &mut f32, step: f32, mut idx: u32, stride: u32, lim: f32| loop {
            if !(*h > hgt(idx)) {
                break;
            }
            *c += 1;
            *h += step;
            idx = idx.wrapping_add(stride);
            if !(lim > (*c).to_f32_lossy()) {
                break;
            }
        };
        // Shrinks `c` (-1 per cell) while h is above the terrain, down to 0.
        let shrink = |c: &mut i32, h: &mut f32, step: f32, mut idx: u32, stride: u32| loop {
            if !(*h > hgt(idx)) {
                break;
            }
            *h -= step;
            let old = *c;
            *c -= 1;
            idx = idx.wrapping_sub(stride);
            if old <= 1 {
                break;
            }
        };
        if sd.x > 0.0 {
            if sd.z > 0.0 {
                let mut h = (cw * j1.to_f32_lossy() - max_z) * vz + max_y;
                if czf > j1.to_f32_lossy() {
                    let idx = at(i0, j1);
                    grow(&mut j1, &mut h, vz * cw, idx, sz, czf);
                }
                if czf > j1.to_f32_lossy() {
                    let idx = at(i1, j1);
                    grow(&mut j1, &mut h, vz * cw, idx, sz, czf);
                }
                if cxf > i1.to_f32_lossy() {
                    let mut h2 = max_y + (i1.to_f32_lossy() * cw - max_x) * vx;
                    let idx = at(i1, j1);
                    grow(&mut i1, &mut h2, vx * cw, idx, sx, cxf);
                }
            } else {
                let mut h = (cw * i1.to_f32_lossy() - max_x) * vx + max_y;
                if cxf > i1.to_f32_lossy() {
                    let idx = at(i1, j1);
                    grow(&mut i1, &mut h, vx * cw, idx, sx, cxf);
                }
                if cxf > i1.to_f32_lossy() {
                    let idx = at(i1, j0);
                    grow(&mut i1, &mut h, vx * cw, idx, sx, cxf);
                }
                if j0 > 0 {
                    let mut h2 = max_y + (j0.to_f32_lossy() * cw - min_z) * vz;
                    let idx = at(i1, j0);
                    shrink(&mut j0, &mut h2, vz * cw, idx, sz);
                }
            }
        } else if sd.z > 0.0 {
            if i0 > 0 {
                let mut h = (i0.to_f32_lossy() * cw - min_x) * vx + max_y;
                let idx = at(i0, j0);
                shrink(&mut i0, &mut h, vx * cw, idx, sx);
                if i0 > 0 {
                    let idx = at(i0, j1);
                    shrink(&mut i0, &mut h, vx * cw, idx, sx);
                }
            }
            if czf > j1.to_f32_lossy() {
                let mut h2 = max_y + (j1.to_f32_lossy() * cw - max_z) * vz;
                let idx = at(i0, j1);
                grow(&mut j1, &mut h2, vz * cw, idx, sz, czf);
            }
        } else {
            if j0 > 0 {
                let mut h = (j0.to_f32_lossy() * cw - min_z) * vz + max_y;
                let idx = at(i1, j0);
                shrink(&mut j0, &mut h, vz * cw, idx, sz);
                if j0 > 0 {
                    let idx = at(i0, j0);
                    shrink(&mut j0, &mut h, vz * cw, idx, sz);
                }
            }
            if i0 > 0 {
                let mut h2 = max_y + (i0.to_f32_lossy() * cw - min_x) * vx;
                let idx = at(i0, j0);
                shrink(&mut i0, &mut h2, vx * cw, idx, sx);
            }
        }
        [i0, j0, i1, j1]
    }
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// The colour getters pass the up vector (0, 1, 0).
const UP: Vector3 = Vector3 { x: 0.0, y: 1.0, z: 0.0 };

/// Computes `0.0 * w` the way x86 `mulss` does: +0 for finite `w`, and the default NaN 0xffc00000 for an infinite one (ARM yields 0x7fc00000 instead).
fn mul_zero_x86(w: f32) -> f32 {
    if w.is_infinite() { f32::from_bits(0xffc0_0000) } else { 0.0 * w }
}

impl LightingManager {
    /// The hill shadow cell of a position, inlined in every hill-shadow reader:
    /// `floor(x * inv_cell_width) * x step + base + floor(z * inv_cell_width) * z step`.
    fn hill_index(&self, x: f32, z: f32) -> usize {
        let k = self.st.borrow().inv_cell_width;
        let i = fast_floor(x * k);
        let j = fast_floor(k * z);
        j.wrapping_mul(self.st.borrow().stride_z)
            .wrapping_add(i.wrapping_mul(self.st.borrow().stride_x).wrapping_add(self.st.borrow().index_offset))
            as usize
    }

    /// Bends the normal toward the up vector by the hill-shadow depth `d`, and normalizes the result when it is not zero.
    fn bend_normal(&self, d: f32, n: &Vector3) -> Vector3 {
        let s = (f64::from(d * tuning().hill_shadow_strength) * 0.01).to_f32_lossy();
        let l = self.st.borrow().hill_shadow_light;
        let mut y = s * l.y + n.y;
        let mut x = n.x + l.x * s;
        let mut z = n.z + l.z * s;
        let len2 = z * z + (y * y + x * x);
        if len2 > 0.0 {
            let inv = 1.0 / len2.sqrt();
            x *= inv;
            y *= inv;
            z *= inv;
        }
        Vector3 { x, y, z }
    }

    /// `hill_normal` returns the normal for a point: it is bent when hill shadows are on
    /// (`hill_shadows`)
    /// and the shadow height over `pos` is above it.
    fn hill_normal(&self, pos: &Vector3, n: &Vector3) -> Vector3 {
        if self.st.borrow().hill_shadows {
            let idx = self.hill_index(pos.x, pos.z);
            let d = self.st.borrow().shadow_depth_at(idx, pos.y);
            if d > 0.0 {
                return self.bend_normal(d, n);
            }
        }
        *n
    }

    /// The squared haze term of GetTerrainColor/Floor and `GetTerrainVertexColors`:
    /// `((z - f1a0) * f1ac + ((y - f19c) * f1a8 + (x - f198) * f1a4))^2`.
    fn haze(&self, p: &Vector3) -> f32 {
        let h = self.st.borrow().haze_origin_and_dir;
        let a = (p.x - h[0]) * h[3];
        let b = (p.y - h[1]) * h[4];
        let c = (p.z - h[2]) * h[5];
        let d = c + (b + a);
        d * d
    }
}

/// Occupant type whose model light uses the flora terrain shadow amount.
const TYPE_FLORA: u32 = 0x7475_8926;
/// Occupant group that also uses the flora terrain shadow amount.
const GROUP_FLORA: u32 = 0x5004;
/// Occupant types that use the automata terrain shadow amount.
const TYPES_AUTOMATA: [u32; 4] = [0x897f_7ec2, 0xc7cc_75f1, 0x496e_5783, 0x480e_6151];
/// Network occupants with this flag are lit like flat ground.
const NETWORK_FLAG_FLAT: u32 = 0x40000;
/// 0xc9da96ea: the lighting values changed (Data1 = `day_factor`, Data2 = `night_factor`, as
/// float bits).
pub const MSG_LIGHTING_CHANGED: u32 = <msg::LightingChanged as MessageId>::ID;
/// 0xc9da96e8 / 0xc9da96e9: `SetTimeOfDay` crossing kNightThreshold (headlights off / on).
pub const MSG_NIGHT_ENDED: u32 = <msg::NightEnded as MessageId>::ID;
pub const MSG_NIGHT_STARTED: u32 = <msg::NightStarted as MessageId>::ID;

thread_local! {
    /// Test stand-in for the view's zoom and rotation when set. Otherwise zoom and rotation are read from the injected view-utilities getter, which reads the same two ints. The view-utilities service has no slot in the `av_iface::sl` bindings yet.
    static VIEW_ZOOM_ROTATION: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// The terrain a model's light is taken from while the models of a neighbouring city's tile are drawn: that tile's
/// own terrain normals and size, in place of the open city's terrain map and size.
#[derive(Clone)]
pub struct TerrainLightSource {
    /// The tile's terrain, answering the normals in the tile's own coordinates.
    pub normals: Rc<dyn TerrainMapInterface>,
    /// The tile's size in metres along X and Z, which model positions are clamped to.
    pub size: [f32; 2],
}

thread_local! {
    /// The terrain [`LightingManager::get_model_light_impl`] reads normals from while a tile's models are drawn;
    /// `None` reads the open city's.
    static MODEL_LIGHT_SOURCE: RefCell<Option<TerrainLightSource>> = const { RefCell::new(None) };
}

/// Puts the previous model light source back when dropped, so a panic inside the scope leaves no tile terrain behind.
struct ModelLightSourceGuard(Option<TerrainLightSource>);

impl Drop for ModelLightSourceGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        MODEL_LIGHT_SOURCE.with(|s| *s.borrow_mut() = previous);
    }
}

impl LightingManager {
    /// Runs `f` with models lit from `source`: the normals under each model come from the tile's own terrain, and
    /// the open city's hill shadows are not applied. The previous source is restored afterwards, even on a panic.
    pub fn with_model_light_source<R>(source: TerrainLightSource, f: impl FnOnce() -> R) -> R {
        let previous = MODEL_LIGHT_SOURCE.with(|s| s.borrow_mut().replace(source));
        let _restore = ModelLightSourceGuard(previous);
        f()
    }
}

/// Where a neighbouring city's tile terrain is lit: the frame [`LightingManager`] gives the tile's terrain
/// vertex colours while it is installed with [`LightingManager::with_tile_terrain_frame`].
///
/// The open city's vertex colours depend on where a vertex lies in two ways: the haze grows along the view across
/// the city, and hill shadows are read from a grid swept over the city's own altitudes. A tile lit with the open
/// city's frame would take the haze of the wrong place (a step in brightness at every seam) and the shadows of the
/// open city's hills. With a frame installed the haze is taken where the tile's vertex lies in the open city's
/// world, held at the open city's own values beyond its edges (where the haze was never meant to be evaluated), and
/// the hill shadows are swept over the tile's own altitudes for the same sun and view rotation.
#[derive(Clone)]
pub struct TileTerrainFrame {
    /// The tile's terrain, whose altitudes cast the tile's hill shadows.
    pub terrain: Rc<dyn TerrainMapInterface>,
    /// The tile's vertex counts along X and Z.
    pub verts: [u32; 2],
    /// Where the tile's origin lies in the open city's world, metres along X and Z.
    pub offset: [f32; 2],
    /// The view rotation (0 to 3) the hill shadows are cast for.
    pub rotation: i32,
}

/// A tile's hill-shadow grid: the strides and base of [`hill_layout`], the tile's altitudes in that layout and the
/// shadow crest over each vertex.
struct TileHillGrid {
    layout: (u32, u32, u32),
    heights: Vec<f32>,
    shadow: Vec<f32>,
}

impl TileHillGrid {
    /// How far the shadow crest lies above vertex `(cell_x, cell_z)`; 0 outside the grid.
    fn shadow_above(&self, cell_x: u32, cell_z: u32) -> f32 {
        let (stride_x, stride_z, index_offset) = self.layout;
        let idx = stride_x.wrapping_mul(cell_x).wrapping_add(index_offset).wrapping_add(stride_z.wrapping_mul(cell_z))
            as usize;
        match (self.shadow.get(idx), self.heights.get(idx)) {
            (Some(s), Some(h)) => *s - *h,
            _ => 0.0,
        }
    }
}

/// The installed tile frame and, once the first vertex needed it, the tile's hill-shadow grid.
type InstalledTileFrame = (TileTerrainFrame, Option<Rc<TileHillGrid>>);

thread_local! {
    /// The frame [`LightingManager::get_terrain_vertex_colors`] lights a tile's terrain in; `None` lights the
    /// open city's.
    static TILE_TERRAIN_FRAME: RefCell<Option<InstalledTileFrame>> = const { RefCell::new(None) };
    /// The night factor the last lighting-changed message carried to the open city's terrain view.
    static BROADCAST_NIGHT_FACTOR: Cell<f32> = const { Cell::new(0.0) };
}

/// The night factor (0 by day) the lighting manager last sent the open city's terrain view with its lighting-changed
/// message: what a neighbouring tile's terrain view takes when it is lit for the same moment, so its water darkens
/// at night exactly as the open city's does.
#[must_use]
pub fn broadcast_night_factor() -> f32 {
    BROADCAST_NIGHT_FACTOR.get()
}

/// Puts the previous tile frame back when dropped, also on a panic.
struct TileTerrainFrameGuard(Option<InstalledTileFrame>);

impl Drop for TileTerrainFrameGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        TILE_TERRAIN_FRAME.with(|s| *s.borrow_mut() = previous);
    }
}

impl LightingManager {
    /// Runs `f` with the terrain vertex colours lit in the frame of a neighbouring city's tile ([`TileTerrainFrame`]).
    /// The previous frame is restored afterwards, even on a panic.
    pub fn with_tile_terrain_frame<R>(frame: TileTerrainFrame, f: impl FnOnce() -> R) -> R {
        let previous = TILE_TERRAIN_FRAME.with(|s| s.borrow_mut().replace((frame, None)));
        let _restore = TileTerrainFrameGuard(previous);
        f()
    }

    /// The installed tile frame and its hill-shadow grid, swept for the current sun the first time it is needed.
    fn tile_terrain_frame(&self) -> Option<(TileTerrainFrame, Option<Rc<TileHillGrid>>)> {
        TILE_TERRAIN_FRAME.with(|s| {
            let mut s = s.borrow_mut();
            let (frame, grid) = s.as_mut()?;
            if grid.is_none() {
                *grid = self.sweep_tile_hill_grid(frame).map(Rc::new);
            }
            Some((frame.clone(), grid.clone()))
        })
    }

    /// The hill shadows of a tile: its altitudes laid out for the view rotation as the open city's are, swept by the
    /// same sun. `None` for a rotation outside 0..=3.
    fn sweep_tile_hill_grid(&self, frame: &TileTerrainFrame) -> Option<TileHillGrid> {
        let (vx, vz) = (frame.verts[0].to_f32_lossy(), frame.verts[1].to_f32_lossy());
        let layout = hill_layout(frame.rotation, vx, vz)?;
        let n = (frame.verts[0] as usize).checked_mul(frame.verts[1] as usize)?;
        let dense = read_hill_altitudes(&*frame.terrain, vx, vz);
        if dense.len() != n {
            return None;
        }
        let mut heights = vec![0.0f32; n];
        scatter_hill_heights(&dense, vx, vz, layout, &mut heights);
        let mut shadow = vec![0.0f32; n];
        let (sun, cell_width) = (self.st.borrow().sun, self.st.borrow().cell_width);
        sweep_hill_shadows_in_layout(sun, cell_width, vx, vz, layout, &heights, &mut shadow, &mut Vec::new());
        Some(TileHillGrid { layout, heights, shadow })
    }

    /// The hill-shadowed terrain vertex colours of a row of a tile's vertices: the open city's formula, with the haze
    /// taken where the vertex lies in the open city's world (held inside the open city's extent) and the shadow
    /// crest from the tile's own grid.
    #[allow(clippy::too_many_arguments)]
    fn tile_terrain_vertex_colors(
        &self,
        frame: &TileTerrainFrame,
        grid: Option<&TileHillGrid>,
        cell_z: i32,
        start_x: i32,
        count: i32,
        normals: *const Vector3,
        normal_stride: i32,
        out_colors: *mut u8,
        color_stride: i32,
    ) {
        let mut src = normals.cast::<u8>();
        let mut dst = out_colors;
        let (f, sc, cw, size_x, size_z) = {
            let st = self.st.borrow();
            (st.floor_color, st.scatter_color, st.cell_width, st.size_x, st.size_z)
        };
        let zc = cell_z.to_f32_lossy() * cw;
        let mut xc = start_x.to_f32_lossy() * cw;
        let mut cell_x = start_x.cast_unsigned();
        let hold = |v: f32, size: f32| v.clamp(0.0, size.max(0.0));
        let world_z = hold(zc + frame.offset[1], size_z);
        for _ in 0..count.max(0) {
            let q = self.haze(&Vector3 { x: hold(xc + frame.offset[0], size_x), y: 0.0, z: world_z });
            let d = grid.map_or(0.0, |g| g.shadow_above(cell_x, cell_z.cast_unsigned()));
            let mut n = read_vec3_at(src);
            if d > 0.0 {
                n = self.bend_normal(d, &n);
            }
            let c = LightingManagerInterface::get_color_vector(self, &n);
            let k = 1.0 - q;
            write_bytes_at(
                dst,
                [
                    unit_to_byte(k * c.x),
                    unit_to_byte(k * c.y),
                    unit_to_byte(k * c.z),
                    unit_to_byte(c.x * f.x + sc.x * q),
                    unit_to_byte(c.y * f.y + sc.y * q),
                    unit_to_byte(c.z * f.z + q * sc.z),
                ],
            );
            src = src.wrapping_offset(normal_stride as isize);
            dst = dst.wrapping_offset(color_stride as isize);
            xc += cw;
            cell_x = cell_x.wrapping_add(1);
        }
    }
}

/// Overrides the zoom and rotation `DoMessage` reads from `SL::spViewUtilities` (tests; `None` = the
/// injected `ViewUtilities`).
pub fn set_view_zoom_and_rotation(v: Option<(i32, i32)>) {
    VIEW_ZOOM_ROTATION.with(|c| c.set(v));
}

/// The view utilities' zoom and rotation.
fn view_zoom_and_rotation() -> (i32, i32) {
    if let Some(v) = VIEW_ZOOM_ROTATION.with(std::cell::Cell::get) {
        return v;
    }
    let (mut z, mut r) = (0, 0);
    av_iface::services::ctx().view_utility_statics().get_zoom_and_rotation(&mut z, &mut r);
    (z, r)
}

/// Used when initialising the light map. Returns the smallest byte 0 of the pixels, starting from 255 and scaled by 1/255; returns 1.0 when there are no pixels.
pub fn darkest_byte0(pixels: &[u32]) -> f32 {
    if pixels.is_empty() {
        return 1.0;
    }
    let mut m = 0xffu8;
    for p in pixels {
        let b = (*p).trunc::<u8>();
        m = if b < m { b } else { m };
    }
    f32::from(m) * INV_255
}

/// The clamp `GetModelLight` and `GetTerrainLighting` inline: `(float)((double)size + -0.001)`, then
/// 0 below zero, the limit above it, else `v` (NaN passes through).
fn clamp_to_size(v: f32, size: f32) -> f32 {
    let m = (f64::from(size) + -0.001).to_f32_lossy();
    if v < 0.0 {
        0.0
    } else if m < v {
        m
    } else {
        v
    }
}

/// The strides and base of the hill-shadow grid for view `rotation` (`heights[x * stride_x + z * stride_z + offset]`
/// over a terrain of `vx` by `vz` vertices), laid out so that the sun's sweep along the grid's rows casts the
/// shadows the rotated view sees; `None` for a rotation outside 0..=3.
fn hill_layout(rotation: i32, vx: f32, vz: f32) -> Option<(u32, u32, u32)> {
    // A float truncated to 64 bits, of which the low 32 are kept; 0 out of range.
    let c64 = |f: f32| -> u32 {
        if f.is_nan() || !(-9.223372e18..9.223372e18).contains(&f) { 0 } else { (f.trunc_sat::<i64>()).trunc::<u32>() }
    };
    match rotation {
        0 => Some((cvttss2si(vz).cast_unsigned(), 1, 0)),
        1 => Some((u32::MAX, cvttss2si(vx).cast_unsigned(), c64(vx + -1.0))),
        2 => Some((cvttss2si(-vz).cast_unsigned(), u32::MAX, c64(vz * vx + -1.0))),
        3 => Some((1, cvttss2si(-vx).cast_unsigned(), c64((vz + -1.0) * vx))),
        _ => None,
    }
}

/// The altitudes of a whole terrain of `vx` by `vz` vertices, densely, row by row along X.
fn read_hill_altitudes(tm: &dyn TerrainMapInterface, vx: f32, vz: f32) -> Vec<f32> {
    let rect = GridRect { x1: 0, y1: 0, x2: cvttss2si(vx + -1.0), y2: cvttss2si(-1.0 + vz) };
    let (nx, nz) = (i64::from((rect.x2 + 1).max(0)), i64::from((rect.y2 + 1).max(0)));
    let mut dense = vec![0.0f32; (nx * nz).wrap::<usize>()];
    tm.get_altitudes(&rect, &mut dense, nx, 1);
    dense
}

/// Puts the dense altitudes ([`read_hill_altitudes`]) into the hill-shadow grid with the strides of `layout`. In
/// three of the four rotations a stride is negative, so each value lands at `offset + z * stride_z + x * stride_x`
/// with wrapping arithmetic, the place the grid's rotated layout gives it.
fn scatter_hill_heights(dense: &[f32], vx: f32, vz: f32, layout: (u32, u32, u32), heights: &mut [f32]) {
    let (stride_x, stride_z, index_offset) = layout;
    let off = i64::from(index_offset);
    let (row, col) = (i64::from(stride_z.cast_signed()), i64::from(stride_x.cast_signed()));
    let (nx, nz) = (i64::from((cvttss2si(vx + -1.0) + 1).max(0)), i64::from((cvttss2si(-1.0 + vz) + 1).max(0)));
    for z in 0..nz {
        for x in 0..nx {
            heights[(off + z * row + x * col).wrap::<usize>()] = dense[(z * nx + x).wrap::<usize>()];
        }
    }
}

/// Sweeps the hill-shadow grid of a terrain of `vx` by `vz` vertices laid out by `layout` ([`hill_layout`]) with
/// [`sweep_hill_shadows`] (with the crest buffer `crest`). The grid's rows run along x, each `vz` heights long, when
/// the next height of a row is one step in z (rotations 0 and 2); they run along z, each `vx` long, at rotations 1
/// and 3. The two shapes only differ on a city that is not square.
#[allow(clippy::too_many_arguments)]
fn sweep_hill_shadows_in_layout(
    sun: Vector3,
    cell_width: f32,
    vx: f32,
    vz: f32,
    layout: (u32, u32, u32),
    heights: &[f32],
    shadow: &mut [f32],
    crest: &mut Vec<f32>,
) -> Option<[i32; 4]> {
    let rows_along_x = layout.1.cast_signed().unsigned_abs() == 1;
    let (rows, row_len) = if rows_along_x { (vx, vz) } else { (vz, vx) };
    sweep_hill_shadows(sun, cell_width, rows, row_len, heights, shadow, crest)
}

/// Sweeps the rows of a hill-shadow grid (`verts_x` rows of `verts_z` heights) with the crest of the shadow the
/// sun casts and writes the shadow height of every vertex into `shadow`. Answers what changed (first column, first
/// row, last column, last row), or `None` when nothing was swept: the sun below the horizon on the sweep's side, a
/// sun too low for the sweep, or a grid never sized. `crest` is the sweep's buffer, resized and zeroed first: a
/// caller sweeping often keeps it between sweeps so none allocates.
fn sweep_hill_shadows(
    sun: Vector3,
    cell_width: f32,
    verts_x: f32,
    verts_z: f32,
    heights: &[f32],
    shadow: &mut [f32],
    crest: &mut Vec<f32>,
) -> Option<[i32; 4]> {
    let (sx, sy, sz) = (sun.x, sun.y, sun.z);
    if sx < 0.0 {
        return None;
    }
    let w = (verts_z.trunc_sat::<i64>()).trunc::<u32>();
    let rows = (verts_x.trunc_sat::<i64>()).trunc::<u32>();
    // The function static `crest`, resized and then zeroed whole.
    crest.clear();
    crest.resize(w as usize, 0.0);
    let slope = -sz / sx;
    if slope > 1.0 || slope < -1.0 {
        return None;
    }
    let step = sy * (cell_width * tuning().hill_shadow_warp) / sx;
    // A grid that was never sized (no terrain yet) has nothing to sweep.
    let needed = u64::from(rows) * u64::from(w);
    if (heights.len() as u64) < needed || (shadow.len() as u64) < needed {
        return None;
    }
    let (mut first_row, mut min_col, mut max_col, mut last_row) = (-1i32, -1i32, 0i32, 0i32);
    let mut base = 0u32;
    let mut row = 0u32;
    while row < rows {
        let (mut first, mut last) = (-1i32, 0i32);
        for col in 0..w {
            let c = col as usize;
            let i = base.wrapping_add(col) as usize;
            let mut v = crest[c];
            let h = heights[i];
            if h > v {
                crest[c] = h;
                v = h;
            }
            if shadow[i] != v {
                shadow[i] = v;
                if first < 0 {
                    first = col.cast_signed();
                }
                last = col.cast_signed();
            }
            crest[c] = v + step;
        }
        if first >= 0 {
            if first_row < 0 {
                first_row = row.cast_signed();
                min_col = first;
                max_col = last;
            } else {
                if first < min_col {
                    min_col = first;
                }
                if last > max_col {
                    max_col = last;
                }
            }
            last_row = row.cast_signed();
        }
        let n = w.wrapping_sub(1);
        if slope > 0.0 {
            for i in 0..n as usize {
                let a = crest[i];
                crest[i] = (crest[i + 1] - a) * slope + a;
            }
        } else {
            let mut k = n.cast_signed();
            while k > 0 {
                let a = crest[k.wrap::<usize>()];
                crest[k.wrap::<usize>()] = a - (crest[k.wrap::<usize>() - 1] - a) * slope;
                k -= 1;
            }
        }
        row += 1;
        base = base.wrapping_add(w);
    }

    Some([min_col, first_row, max_col, last_row])
}

/// Union of two rectangles: the minimum of the two first corners and the maximum of the two last corners.
fn union_rect(a: &[i32; 4], b: &[i32; 4]) -> [i32; 4] {
    [
        if a[0] < b[0] { a[0] } else { b[0] },
        if a[1] < b[1] { a[1] } else { b[1] },
        if a[2] > b[2] { a[2] } else { b[2] },
        if a[3] > b[3] { a[3] } else { b[3] },
    ]
}

fn rect(r: &[i32; 4]) -> GridRect<i32> {
    GridRect { x1: r[0], y1: r[1], x2: r[2], y2: r[3] }
}

/// Reads the altitudes of a rectangle into a slice, with two strides.
type AltitudeReader<'a> = dyn Fn(&GridRect<i32>, &mut [f32], i64, i64) + 'a;

/// Reads altitudes over `r` into `out` from element `base`, with `row` elements between rows and `col` elements between columns. The strides are negative in two of the four view rotations, so the writes land below `base`, which a slice cannot index (it panics with hill shadows on). The rectangle is therefore read densely (row = width, col = 1) and scattered with those strides, so each element gets the same value. Empty rectangles write nothing (when `(dz | dx) < 0`).
fn read_altitudes_strided(
    get_altitudes: &AltitudeReader<'_>,
    r: &[i32; 4],
    out: &mut [f32],
    base: i64,
    row: i64,
    col: i64,
) {
    let (dx, dz) = (r[2].wrapping_sub(r[0]), r[3].wrapping_sub(r[1]));
    if (dz | dx) < 0 {
        return;
    }
    let (w, h) = (i64::from(dx) + 1, i64::from(dz) + 1);
    let mut dense = vec![0.0f32; (w * h).wrap::<usize>()];
    get_altitudes(&rect(r), &mut dense, w, 1);
    for z in 0..h {
        for x in 0..w {
            out[(base + z * row + x * col).wrap::<usize>()] = dense[(z * w + x).wrap::<usize>()];
        }
    }
}

impl LightingManager {
    /// The lighting-changed message 0xc9da96ea, carrying `day_factor` and `night_factor`.
    fn lighting_changed_message(&self) -> MessageRef {
        let m = StandardMessage::with_type(MSG_LIGHTING_CHANGED);
        m.set_data(1, u64::from(self.st.borrow().day_factor.to_bits()));
        let night = self.st.borrow().night_factor;
        m.set_data(2, u64::from(night.to_bits()));
        BROADCAST_NIGHT_FACTOR.set(night);
        m
    }

    /// Re-reads the terrain altitudes over `r` into the height buffer, starting at the cell `r[0] * x step + base + r[1] * z step` and stepping by (z step, x step),
    /// then recomputes the hill shadows. If something changed (a changed marker >= 0), converts the hill rectangle to a terrain rectangle and re-runs lighting.
    /// Returns whether lighting ran.
    fn reread_hill_rect(&self, terrain: &dyn TerrainInterface, r: &[i32; 4]) -> bool {
        let sx = self.st.borrow().stride_x;
        let sz = self.st.borrow().stride_z;
        let idx = (r[0].cast_unsigned())
            .wrapping_mul(sx)
            .wrapping_add(self.st.borrow().index_offset)
            .wrapping_add((r[1].cast_unsigned()).wrapping_mul(sz));
        {
            // The terrain call below is a COM call: the heights are moved out so no state borrow is held across it.
            let mut h = std::mem::take(&mut self.st.borrow_mut().heights);
            read_altitudes_strided(
                &|q, o, a, b| terrain.get_altitudes(q, o, a, b),
                r,
                &mut h,
                i64::from(idx),
                i64::from(sz.cast_signed()),
                i64::from(sx.cast_signed()),
            );
            self.st.borrow_mut().heights = h;
        }
        self.find_hill_shadows();
        let hr = self.st.borrow().hill_rect;
        if hr[1] < 0 {
            return false;
        }
        let (_, rot) = view_zoom_and_rotation();
        let (mut out, vx, vz) = {
            let st = self.st.borrow();
            (st.pending_rect, st.verts_x, st.verts_z)
        };
        hill_to_terrain_rect(rot, cvttss2si(vx), cvttss2si(vz), &hr, &mut out);
        self.st.borrow_mut().pending_rect = out;
        terrain.do_lighting(&rect(&out));
        true
    }

    /// Handles incoming messages. Always returns true.
    /// 0x278e6003 (terrain heights changed; with a terrain and hill shadows): the rect is (Data1 >> 16, Data2 >> 16, Data1 & 0xffff, Data2 & 0xffff).
    /// While batching (`batching`) it is unioned into the pending rect. Otherwise, with the terrain initialized, the heights of that rect and the hill shadows are recomputed.
    /// 0xc9f775bb (render properties): kLightingUpdateDelta is float property 6, and `hill_shadows` is int property 12 above 1.
    /// When that flipped, zoom and rotation are updated, the 0xc9da96ea message is sent and the renderer forces a full redraw.
    /// 0x2b96b3ea (city init): the terrain and terrain map come from the city services (the terrain's batching flag is set to 0), the map sizes are set,
    /// the two height vectors (`heights`, `shadow_heights`) are resized, then the zoom and rotation change is applied.
    /// 0xa6b79601 (view zoomed): the zoom and rotation change is applied with the two values from the message.
    /// 0xea3b0af1 (batch start): `batching` is set to 1, and the pending rect is set to (the grid width as int, the grid height as int, 0, 0).
    /// 0x6a3b0afd (batch end): `batching` is set to 0. With hill shadows, the pending rect's x0 <= x1 and the terrain initialized, the heights of the pending rect
    /// and the hill shadows are recomputed and the terrain is redisplayed for (0, 0, pending rect, 0).
    /// 0xc53d10aa: reads properties.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        match msg.get_type() {
            <msg::TerrainEditA as MessageId>::ID => {
                let terrain = self.terrain.borrow().clone();
                let Some(terrain) = terrain else { return true };
                if !self.st.borrow().hill_shadows {
                    return true;
                }
                // A message that does not decode carries no edit.
                let Some(edit) = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)) else {
                    return true;
                };
                let (d1, d2) = (edit.x_span, edit.z_span);
                let r = [
                    (d1 >> 16).cast_signed(),
                    (d2 >> 16).cast_signed(),
                    (d1 & 0xffff).cast_signed(),
                    (d2 & 0xffff).cast_signed(),
                ];
                {
                    let mut st = self.st.borrow_mut();
                    if st.batching != 0 {
                        st.pending_rect = union_rect(&st.pending_rect, &r);
                        return true;
                    }
                }
                if !terrain.is_initialized() {
                    return true;
                }
                self.reread_hill_rect(&*terrain, &r);
            }
            <msg::EffectsParsed as MessageId>::ID => {
                let rp = ctx().render_properties();
                let mut k = tuning();
                k.lighting_update_delta = rp.float_value(6);
                set_tuning(k);
                let old = self.st.borrow().hill_shadows;
                let new = rp.int_value(12) > 1;
                self.st.borrow_mut().hill_shadows = new;
                if old == new {
                    return true;
                }
                let (zoom, rot) = view_zoom_and_rotation();
                self.do_zoom_and_rotation_change(zoom, rot);
                let m = self.lighting_changed_message();
                ms2().expect("SL::spMS2 (not checked)").message_send(&m);
                force_full_redraw();
            }
            <msg::CityInitA as MessageId>::ID => {
                let t = ctx().try_terrain();
                *self.terrain.borrow_mut() = t;
                if self.terrain.borrow().is_some() {
                    self.st.borrow_mut().batching = 0;
                }
                let tm = ctx().try_terrain_map();
                *self.terrain_map.borrow_mut() = tm.clone();
                let tm = tm.expect("SL::spTerrainMap (not checked)");
                let cw = tm.cell_width();
                self.st.borrow_mut().cell_width = cw;
                self.st.borrow_mut().inv_cell_width = 1.0 / cw;
                self.st.borrow_mut().cells_x = tm.cell_count_x().to_f32_lossy();
                let cz = tm.cell_count_z().to_f32_lossy();
                self.st.borrow_mut().cells_z = cz;
                let cx = self.st.borrow().cells_x;
                let cw = self.st.borrow().cell_width;
                let vx = cx + 1.0;
                let vz = 1.0 + cz;
                self.st.borrow_mut().verts_x = vx;
                self.st.borrow_mut().verts_z = vz;
                self.st.borrow_mut().size_x = cx * cw;
                self.st.borrow_mut().size_z = cw * cz;
                // `cvttss2si` to 64 bits with the 2^63 fold of a float -> size_t conversion.
                let n = vz * vx;
                let n = if n >= 9.223_372e18 {
                    ((n - 9.223_372e18).trunc_sat::<i64>().cast_unsigned()) ^ 0x8000_0000_0000_0000
                } else {
                    (n.trunc_sat::<i64>()).cast_unsigned()
                };
                self.st.borrow_mut().heights.resize(n.wrap::<usize>(), 0.0);
                let len = self.st.borrow().heights.len();
                self.st.borrow_mut().shadow_heights.resize(len, 0.0);
                let (zoom, rot) = view_zoom_and_rotation();
                self.do_zoom_and_rotation_change(zoom, rot);
            }
            <msg::PostViewZoom as MessageId>::ID => {
                // The camera's (zoom, rotation) pair.
                if let Some((zoom, rot)) = read_i32_pair(msg.get_data(2).wrap::<usize>() as *const i32) {
                    self.do_zoom_and_rotation_change(zoom, rot);
                }
            }
            <msg::LongTerrainOperationBegin as MessageId>::ID => {
                self.st.borrow_mut().batching = 1;
                let (vx, vz) = {
                    let st = self.st.borrow();
                    (st.verts_x, st.verts_z)
                };
                self.st.borrow_mut().pending_rect = [cvttss2si(vx), cvttss2si(vz), 0, 0];
            }
            <msg::SeaportRebuildWaterMap as MessageId>::ID => {
                self.st.borrow_mut().batching = 0;
                if !self.st.borrow().hill_shadows {
                    return true;
                }
                let r = self.st.borrow().pending_rect;
                if r[0] > r[2] {
                    return true;
                }
                let terrain = self.terrain.borrow().clone().expect("+0x28 (the original does not check)");
                if !terrain.is_initialized() {
                    return true;
                }
                if self.reread_hill_rect(&*terrain, &r) {
                    let pending = self.st.borrow().pending_rect;
                    terrain.redisplay_terrain_rect(false, false, &rect(&pending), 0);
                }
            }
            <msg::ExemplarChanged as MessageId>::ID => self.read_properties(),
            _ => {}
        }
        true
    }

    /// Sets the time of day to `t`. Going back in time uses the season's current month minus one
    /// from the weather simulation; the hour is stored from `t`, and the time-dependent lighting
    /// values are then updated. When the global light moved more than kLightingUpdateDelta from the
    /// last sent one and a terrain map exists: with the MS2 service, a crossing of the night threshold
    /// against the last one posts 0xc9da96e8/9 (unless render bool 28 is set); the `day_factor` and
    /// `night_factor` fields are recomputed and 0xc9da96ea is sent. Then the previous light values are
    /// set to the current ones and the night flag is stored. Returns whether the light moved.
    pub fn set_time_of_day_impl(&self, t: f32) -> bool {
        if self.st.borrow().time_of_day > t {
            let ws = ctx().weather_sim();
            self.st.borrow_mut().month = ws.get_current_season_month().wrapping_sub(1);
        }
        self.st.borrow_mut().time_of_day = t;
        self.set_time_dependent_lighting_values();
        let g = self.st.borrow().global_light;
        let last = self.st.borrow().last_sent_light_bits.map(f32::from_bits);
        let dy = last[1] - g.y;
        let (dx, dz) = (last[0] - g.x, last[2] - g.z);
        let (sx, sz) = (dx * dx, dz * dz);
        let dist = (sz + (sx + dy * dy)).sqrt();
        let delta = tuning().lighting_update_delta;
        if !(dist > delta) || self.terrain_map.borrow().is_none() {
            return dist > delta;
        }
        let base = self.st.borrow().base_light;
        let thr = tuning().night_threshold;
        let night = thr > base.x;
        if let Some(ms2) = ms2() {
            let last_base = last[3];
            if (thr > last_base) != night {
                let rp = ctx().render_properties();
                if !rp.bool_value(28) {
                    let m =
                        StandardMessage::with_type(if thr > last_base { MSG_NIGHT_ENDED } else { MSG_NIGHT_STARTED });
                    let m: MessageRef = m;
                    ms2.message_post(&m, false);
                }
            }
            let thr = tuning().night_threshold;
            let b = self.st.borrow().base_light.x;
            let f120 = self.st.borrow().darkest_light;
            let span = thr - f120;
            // Uses 9.9999997e-05 in place of a span that is exactly zero.
            let span = if span == 0.0 { f32::from_bits(0x38d1_b717) } else { span };
            self.st.borrow_mut().day_factor = day_factor_for(b, thr);
            let n = 1.0 - (b - f120) / span;
            self.st.borrow_mut().night_factor = if 0.0 > n { 0.0 } else { n };
            let m = self.lighting_changed_message();
            ms2.message_send(&m);
        }
        let g = self.st.borrow().global_light;
        let b = self.st.borrow().base_light;
        self.st.borrow_mut().last_sent_light_bits = [g.x, g.y, g.z, b.x, b.y, b.z].map(f32::to_bits);
        self.st.borrow_mut().night = night;
        dist > delta
    }

    /// Computes the light for a model instance into `out`. The world bounds start as min (1,1,1) and max 0. If the owner is an occupant, the shadow amount is chosen: flora for type 0x74758926 or group 0x5004, automata for four types, otherwise the model amount. A network occupant with flag 0x40000 gets the light of flat ground and returns early. With kTestTerrainShadowing, the result is a checker pattern at the bounds' centre. Otherwise the normal is: with hill shadows, the up vector bent under the shadow over the centre; without, the terrain normal at the centre (when the bounds are under 50 m) or the mean of the four corners. Light = ((1 - c) * (1 - amount) + c) * global light, where c = GetModelColor(normal). Always returns true.
    pub fn get_model_light_impl(&self, model: &dyn ModelInstanceInterface, out: &mut Vector3) -> bool {
        let k = tuning();
        let mut amount = k.model_terrain_shadow_amount;
        let mut b = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3::default() };
        model.get_world_bounds(&mut b);
        let lit = |c: Vector3, amount: f32| -> Vector3 {
            let a = 1.0 - amount;
            let g = self.st.borrow().global_light;
            Vector3 {
                x: ((1.0 - c.x) * a + c.x) * g.x,
                y: ((1.0 - c.y) * a + c.y) * g.y,
                z: ((1.0 - c.z) * a + c.z) * g.z,
            }
        };
        if let Some(owner) = model.get_owner()
            && let Some(occ) = av_iface::handle_occupant(&owner)
        {
            let ty = occ.get_type();
            // the owner is read a second time before it is asked for its network piece
            let net = model.get_owner().and_then(|_| occ.as_network_occupant());
            if let Some(n) = &net
                && n.has_network_flag(NETWORK_FLAG_FLAT)
            {
                *out = lit(self.get_model_color(&UP), amount);
                return true;
            }
            if ty == TYPE_FLORA || occ.is_occupant_group(GROUP_FLORA) {
                amount = k.flora_terrain_shadow_amount;
            } else if TYPES_AUTOMATA.contains(&ty) {
                amount = k.automata_terrain_shadow_amount;
            }
        }
        if k.test_terrain_shadowing {
            let x = b.min.x + b.max.x;
            let z = b.min.z + b.max.z;
            out.x = (x * 0.5) % 256.0 * 0.003_906_25;
            out.y = (z * 0.5) % 256.0 * 0.003_906_25;
            out.z = 1.0;
            return true;
        }
        let mut n = Vector3::default();
        let source = MODEL_LIGHT_SOURCE.with(|s| s.borrow().clone());
        if self.st.borrow().hill_shadows {
            n = UP;
            let cx = f32::midpoint(b.min.x, b.max.x);
            let cz = f32::midpoint(b.min.z, b.max.z);
            // The hill shadow grid covers only the open city, so a model of another tile stands in no shadow.
            if source.is_none()
                && cx >= 0.0
                && cz >= 0.0
                && self.st.borrow().size_x > cx
                && self.st.borrow().size_z > cz
            {
                let y = f32::midpoint(b.min.y, b.max.y);
                let d = self.st.borrow().shadow_depth_at(self.hill_index(cx, cz), y);
                if d > 0.0 {
                    n = self.bend_normal(d, &UP);
                }
            }
        } else {
            let (tm, sx, sz) = match source {
                Some(source) => (source.normals, source.size[0], source.size[1]),
                None => {
                    let tm = self.terrain_map.borrow().clone().expect("the open city's terrain map");
                    (tm, self.st.borrow().size_x, self.st.borrow().size_z)
                }
            };
            let dx = b.max.x - b.min.x;
            let dz = b.max.z - b.min.z;
            let m = if dz > dx { dz } else { dx };
            if 50.0 > m {
                let cx = f32::midpoint(b.max.x, b.min.x);
                let cz = f32::midpoint(b.max.z, b.min.z);
                tm.get_lerped_normal(clamp_to_size(cx, sx), clamp_to_size(cz, sz), &mut n);
            } else {
                // The first corner is copied, and the other three are added as `s + acc`.
                let mut s = Vector3::default();
                tm.get_lerped_normal(clamp_to_size(b.min.x, sx), clamp_to_size(b.min.z, sz), &mut s);
                n = s;
                for (x, z) in [(b.min.x, b.max.z), (b.max.x, b.min.z), (b.max.x, b.max.z)] {
                    tm.get_lerped_normal(clamp_to_size(x, sx), clamp_to_size(z, sz), &mut s);
                    n = Vector3 { x: s.x + n.x, y: s.y + n.y, z: s.z + n.z };
                }
                n = Vector3 { x: n.x * 0.25, y: n.y * 0.25, z: n.z * 0.25 };
            }
        }
        *out = lit(self.get_model_color(&n), amount);
        true
    }
}

/// Forces the renderer to redraw everything. This runs at the end of the lighting tint set and
/// reset steps.
/// The original game calls it without a null check.
fn force_full_redraw() {
    let r = ctx().renderer();
    let r = r.clone();
    r.force_full_redraw();
}

/// The day factor for a base light `b` and night threshold `thr`: how far above the threshold the light is, scaled to the room left under 1.0, never negative. A threshold of exactly 1.0 (no room) uses a tiny divisor instead of dividing by zero, so the result stays finite.
fn day_factor_for(b: f32, thr: f32) -> f32 {
    let room = 1.0 - thr;
    let room = if room == 0.0 { f32::from_bits(0x38d1_b717) } else { room };
    let a = (b - thr) / room;
    if 0.0 > a { 0.0 } else { a }
}

#[cfg(test)]
mod tests_day_factor {
    use super::day_factor_for;

    #[test]
    fn threshold_of_one_gives_finite_day_factor() {
        for b in [0.0, 0.5, 1.0, 1.5] {
            assert!(day_factor_for(b, 1.0).is_finite(), "b={b}");
        }
        assert_eq!(day_factor_for(1.0, 1.0), 0.0);
    }

    #[test]
    fn regular_threshold_is_unchanged() {
        assert_eq!(day_factor_for(0.75, 0.5), (0.75f32 - 0.5) / (1.0 - 0.5));
        assert_eq!(day_factor_for(0.25, 0.5), 0.0);
    }
}

#[cfg(test)]
mod tests_strided_altitudes;

#[cfg(test)]
mod tests_large_city;

#[cfg(test)]
mod tests_model_light_source;

#[cfg(test)]
mod tests_bounds {
    use super::*;

    fn img(w: i32, h: i32) -> ImageARGB8 {
        ImageARGB8 { pixels: vec![0xff10_2030; (w * h) as usize], width: w, height: h, pitch: w }
    }

    #[test]
    fn sample_color_lerp_survives_edge_and_out_of_range_coordinates() {
        let im = img(4, 4);
        for (u, v) in [(1.0, 1.0), (2.0, 5.0), (-1.0, -3.0), (f32::NAN, 0.5), (1.0, 0.0)] {
            let c = im.sample_color_lerp(u, v);
            assert!(c.iter().all(|x| x.is_finite()), "u={u} v={v}");
        }
    }

    #[test]
    fn curve_lookup_handles_empty_and_out_of_range() {
        assert_eq!(curve_vec3(&[], u32::MAX, 0.5).x, 0.0);
        let c = [Vector3 { x: 1.0, y: 1.0, z: 1.0 }, Vector3 { x: 0.0, y: 0.0, z: 0.0 }];
        for t in [-2.0, 0.0, 1.0, 1.5, 100.0] {
            let _ = curve_vec3(&c, 1, t);
        }
    }

    #[test]
    fn color_map_rejects_oversized_and_overflowing_dimensions() {
        assert!(color_map_from_pixels(u32::MAX, u32::MAX, |_, _| 0).is_none());
        assert!(color_map_from_pixels(MAX_COLOR_MAP_DIM + 1, 1, |_, _| 0).is_none());
        let m = color_map_from_pixels(2, 2, |_, _| 0x1122_3344).expect("small map");
        assert_eq!(m.pixels.len(), 4);
    }
}

#[cfg(test)]
mod tests_state {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    fn v3(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3 { x, y, z }
    }

    /// The plain-data core carries no interior mutability, so it can cross threads.
    #[test]
    fn lighting_state_is_send_and_sync() {
        assert_send_sync::<LightingState>();
        assert_send_sync::<ImageARGB8>();
    }

    #[test]
    fn blank_state_has_the_construction_values() {
        let st = LightingState::blank();
        assert_eq!(st.time_of_day, 11.0);
        assert_eq!(st.day_factor, 1.0);
        assert_eq!(st.night_factor, 0.0);
        assert_eq!(st.global_light, v3(1.0, 1.0, 1.0));
        assert!(!st.initialized && !st.hill_shadows);
        let lm = LightingManager::blank();
        assert_eq!(lm.st.borrow().time_of_day, 11.0);
    }

    /// Empty curves never index out of bounds: they give black light and no scatter.
    #[test]
    fn empty_curves_give_zero_values() {
        let st = LightingState::blank();
        assert_eq!(st.base_light_at(0.3, 0.2), Vector3::default());
        assert_eq!(st.scatter_color_at(0.3, 0.2), Vector3::default());
        assert_eq!(st.scatter_strength_at(0.7), 0.0);
    }

    #[test]
    fn single_key_curves_return_their_key() {
        let mut st = LightingState::blank();
        st.light_curve = vec![v3(0.25, 0.5, 0.75)];
        st.scatter_curve = vec![0.5];
        assert_eq!(st.base_light_at(0.9, 0.1), v3(0.25, 0.5, 0.75));
        assert_eq!(st.scatter_strength_at(0.9), 0.5);
    }

    /// The hour 0, 24 and values outside the day all stay finite (time-of-day wrapping).
    #[test]
    fn time_of_day_wrapping_stays_finite() {
        let mut st = LightingState::blank();
        let (night, day) = (v3(0.1, 0.1, 0.2), v3(1.0, 0.9, 0.8));
        st.light_curve = vec![night, night, day, day, day, day, night, night];
        st.scatter_curve = vec![0.0, 0.5, 0.5, 0.0];
        st.scatter_color_curve = vec![v3(0.3, 0.3, 0.3)];
        for t in [0.0, 11.0, 23.999, 24.0, 48.0, -3.0, f32::NAN] {
            st.time_of_day = t;
            st.update_time_dependent_values(false, 0.5);
            let g = st.global_light;
            assert!(g.x.is_finite() && g.y.is_finite() && g.z.is_finite() || t.is_nan(), "t={t}");
            assert!(st.scatter_strength.is_finite() || t.is_nan(), "t={t}");
        }
    }

    #[test]
    fn floor_colour_is_the_global_light_times_the_floor_factor() {
        let mut st = LightingState::blank();
        st.light_curve = vec![v3(1.0, 1.0, 1.0)];
        st.update_time_dependent_values(true, 0.5);
        assert_eq!(st.global_light, v3(1.0, 1.0, 1.0));
        assert_eq!(st.floor_color, v3(0.5, 0.5, 0.5));
        assert_eq!(st.scatter_color, Vector3::default());
        assert_eq!(st.scatter_strength, 0.0);
    }

    #[test]
    fn full_tint_replaces_the_global_light() {
        let mut st = LightingState::blank();
        st.light_curve = vec![v3(1.0, 1.0, 1.0)];
        st.tint_on = true;
        st.tint_amount = 1.0;
        st.tint_color = v3(0.2, 0.4, 0.6);
        st.update_time_dependent_values(false, 1.0);
        let g = st.global_light;
        assert!((g.x - 0.2).abs() < 1e-6 && (g.y - 0.4).abs() < 1e-6 && (g.z - 0.6).abs() < 1e-6);
    }

    #[test]
    fn shadow_depth_helpers_ignore_missing_vertices() {
        let mut st = LightingState::blank();
        assert_eq!(st.shadow_depth_at(0, 1.0), 0.0);
        assert_eq!(st.shadow_depth_over_terrain(3, 1.0), 0.0);
        assert_eq!(st.shadow_height_above_terrain(usize::MAX), 0.0);
        st.shadow_heights = vec![5.0];
        st.heights = vec![1.0];
        assert_eq!(st.shadow_depth_at(0, 2.0), 3.0);
        assert_eq!(st.shadow_depth_over_terrain(0, 2.0), 4.0);
        assert_eq!(st.shadow_height_above_terrain(0), 4.0);
        assert_eq!(st.shadow_height_above_terrain(1), 0.0);
    }

    #[test]
    fn env_texel_needs_both_maps_and_a_pixel() {
        let mut st = LightingState::blank();
        let d = v3(0.0, 1.0, 0.0);
        assert!(st.env_texel_color(&d).is_none());
        let one = |p: u32| Box::new(ImageARGB8 { pixels: vec![p], width: 1, height: 1, pitch: 1 });
        st.env_map = Some(one(0));
        assert!(st.env_texel_color(&d).is_none(), "no colour map");
        st.env_color_map = Some(Box::new(ImageARGB8 { pixels: Vec::new(), width: 1, height: 1, pitch: 1 }));
        assert!(st.env_texel_color(&d).is_none(), "no pixel");
        st.env_color_map = Some(one(0x00ff_0000));
        let c = st.env_texel_color(&d).expect("texel");
        assert_eq!((c.x, c.y), (0.0, 0.0));
        assert!((c.z - 1.0).abs() < 1e-5);
    }

    #[test]
    fn fast_floor_and_ceil_round_like_the_original() {
        assert_eq!((fast_floor(2.7), fast_floor(3.0)), (2, 3));
        assert_eq!((fast_ceil(2.2), fast_ceil(3.0)), (3, 3));
    }

    #[test]
    fn hill_shadows_need_a_sized_grid() {
        let lm = LightingManager::blank();
        {
            let mut st = lm.st.borrow_mut();
            st.sun = v3(1.0, -1.0, -1.0);
            st.verts_x = 2.0;
            st.verts_z = 3.0;
            st.cell_width = 1.0;
        }
        lm.find_hill_shadows();
        assert_eq!(lm.st.borrow().hill_rect, [0; 4], "unsized grids are left alone");
        {
            let mut st = lm.st.borrow_mut();
            st.heights = vec![0.0; 6];
            st.shadow_heights = vec![0.0; 6];
            st.heights[0] = 10.0;
        }
        lm.find_hill_shadows();
        assert_eq!(lm.st.borrow().shadow_heights[0], 10.0);
    }

    /// Behaviour: sweeping hill shadows on a manager whose terrain grid was never sized writes no shadow or height,
    /// and records the "nothing changed" rect [-1, -1, 0, 0] (first column and row unset) instead of the built [0; 4].
    /// Why: with no terrain there is nothing to light, so the shadow heights and the heights stay empty; the sweep of
    /// zero rows still runs and reports that no vertex changed.
    #[test]
    fn find_hill_shadows_on_a_blank_manager_leaves_the_state_untouched() {
        let lm = LightingManager::blank();
        let before = {
            let st = lm.st.borrow();
            (st.shadow_heights.clone(), st.heights.clone(), st.hill_rect)
        };
        assert_eq!(before, (Vec::new(), Vec::new(), [0; 4]));
        lm.find_hill_shadows();
        let st = lm.st.borrow();
        assert_eq!(st.shadow_heights, Vec::<f32>::new());
        assert_eq!(st.heights, Vec::<f32>::new());
        assert_eq!(st.hill_rect, [-1, -1, 0, 0]);
    }

    /// Behaviour: the hill-shadow sweep writes, row by row, the height of the shadow crest over every vertex and
    /// reports the rect of vertices whose shadow height changed.
    /// Why: each row inherits the crest of the previous one raised by `step` (the sun's height over its distance
    /// along the sweep) and blended toward its neighbour by the sun's lateral slope; a terrain vertex above the crest
    /// raises the crest to its own height.
    ///
    /// Hand computation. Sun (2, 1, 1), cell width 10, warp 0.7: step = 1 * (10 * 0.7) / 2 = 3.5; slope = -1 / 2 =
    /// -0.5, so the blend pass sets crest[k] = (crest[k] + crest[k-1]) / 2 for k = 2 then 1 (using the not yet
    /// blended left neighbour). Heights per row: [10, 0, 0], [0, 0, 0], [0, 20, 0]; shadow starts at zero.
    /// Row 0: crest [0,0,0]; vertex 0 lifts it to 10 -> shadow [10, 0, 0]; crest + step = [13.5, 3.5, 3.5]; blend
    /// k=2: 3.5, k=1: (3.5+13.5)/2 = 8.5 -> [13.5, 8.5, 3.5].
    /// Row 1: shadow [13.5, 8.5, 3.5]; + step = [17, 12, 7]; blend k=2: 9.5, k=1: 14.5 -> [17, 14.5, 9.5].
    /// Row 2: vertex 1 (20) beats 14.5 -> shadow [17, 20, 9.5]. Changed vertices: row 0 col 0; rows 1 and 2 cols
    /// 0..=2, so the rect is [0, 0, 2, 2].
    #[test]
    fn hill_shadow_sweep_writes_every_shadow_height_and_the_changed_rect() {
        assert_eq!(tuning().hill_shadow_warp, 0.7);
        let heights = [10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 20.0, 0.0];
        let mut shadow = [0.0f32; 9];
        let rect = sweep_hill_shadows(v3(2.0, 1.0, 1.0), 10.0, 3.0, 3.0, &heights, &mut shadow, &mut Vec::new());
        assert_eq!(rect, Some([0, 0, 2, 2]));
        assert_eq!(shadow, [10.0, 0.0, 0.0, 13.5, 8.5, 3.5, 17.0, 20.0, 9.5]);
        // Row 0 columns 1 and 2 start at zero and the first crest there is zero, so they did not change; running
        // the sweep again finds nothing new anywhere.
        let again = sweep_hill_shadows(v3(2.0, 1.0, 1.0), 10.0, 3.0, 3.0, &heights, &mut shadow, &mut Vec::new());
        assert_eq!(again, Some([-1, -1, 0, 0]));
        assert_eq!(shadow, [10.0, 0.0, 0.0, 13.5, 8.5, 3.5, 17.0, 20.0, 9.5]);
    }

    /// Behaviour: hill-shadow sweeps share one crest buffer, which a sweep resizes and zeroes before use: a sweep
    /// with a short buffer left dirty by an earlier one writes the same shadow heights as the hand computation above,
    /// and the city's sweeps (`find_hill_shadows`) keep reusing the buffer the first one sized.
    /// Why: every terrain edit sweeps the whole vertex grid; allocating and zeroing a fresh crest row per sweep added
    /// an allocation to each edit of a long road or lot levelling drag.
    #[test]
    fn hill_shadow_sweeps_reuse_one_crest_buffer() {
        let heights = [10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 20.0, 0.0];
        let expected = [10.0, 0.0, 0.0, 13.5, 8.5, 3.5, 17.0, 20.0, 9.5];
        let sun = v3(2.0, 1.0, 1.0);
        let mut crest = vec![99.0f32];
        let mut shadow = [0.0f32; 9];
        assert_eq!(sweep_hill_shadows(sun, 10.0, 3.0, 3.0, &heights, &mut shadow, &mut crest), Some([0, 0, 2, 2]));
        assert_eq!(shadow, expected);
        let mut fresh = [0.0f32; 9];
        sweep_hill_shadows(sun, 10.0, 3.0, 3.0, &heights, &mut fresh, &mut crest);
        assert_eq!(fresh, expected, "the dirty buffer is zeroed first");

        let lm = LightingManager::blank();
        {
            let mut st = lm.st.borrow_mut();
            (st.verts_x, st.verts_z, st.stride_x, st.stride_z, st.index_offset) = (3.0, 3.0, 3, 1, 0);
            (st.sun, st.cell_width) = (sun, 10.0);
            (st.heights, st.shadow_heights) = (heights.to_vec(), vec![0.0; 9]);
        }
        lm.find_hill_shadows();
        let (buffer, len) = {
            let st = lm.st.borrow();
            assert_eq!((st.shadow_heights.as_slice(), st.hill_rect), (expected.as_slice(), [0, 0, 2, 2]));
            (st.crest.as_ptr(), st.crest.len())
        };
        assert_eq!(len, 3, "one crest height per vertex of a row");
        lm.st.borrow_mut().shadow_heights.fill(0.0);
        lm.find_hill_shadows();
        let st = lm.st.borrow();
        assert_eq!(st.shadow_heights, expected);
        assert_eq!(st.crest.as_ptr(), buffer, "the next sweep reuses the buffer");
    }

    /// Behaviour: the vertex-colour entry points do nothing when either the input normals or the output buffer is
    /// null: the other buffer and the manager state stay byte-for-byte as they were.
    /// Why: the legacy callers may pass a null pointer for an absent buffer, and a write through it would crash.
    #[test]
    fn hill_rect_mapping_ignores_unknown_rotations() {
        let mut out = [9; 4];
        hill_to_terrain_rect(7, 10, 10, &[1, 2, 3, 4], &mut out);
        assert_eq!(out, [9; 4]);
        hill_to_terrain_rect(0, 10, 10, &[1, 2, 3, 4], &mut out);
        assert_eq!(out, [2, 1, 4, 3]);
    }
}
