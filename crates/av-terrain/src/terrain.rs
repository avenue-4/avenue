//! Static initialisation and exit-time destructors for the terrain module's global tables. The terrain type itself is defined elsewhere.

use framework::object::RoleLookup as _;

use ::av_lib::load_save::write_serializable_rc;
use av_api::msg::{self, MessageId, MessageServer2Ext};
use std::cell::RefCell;
use std::collections::{BTreeMap, LinkedList};
use std::sync::Mutex;

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_api::services::ctx;
use av_iface::ResponseCurve;
use framework::class_registry::GuidClock;
use framework::libcxx::UnorderedMap;
use framework::random::Random;

/// Salt `XORed` into the seed of the terrain random generator.
pub const RAND_SEED_XOR: u32 = 0x4c09_c543;

/// Largest vertex count along one side of the terrain grid (4096 cells plus one).
const MAX_VERTS_PER_SIDE: u32 = 4097;

/// Terrain type names: a single entry, "Tropical".
pub const K_TERRAIN_TYPE_NAMES: [&str; 1] = ["Tropical"];

/// Empty-rectangle sentinel: two `i32::MAX` values followed by two `i32::MIN` values.
pub const K_EMPTY_RECT: [i32; 4] = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];

/// Surface cover texture info, stored in the surface cover texture map. It is zeroed and then filled in when texture info is read.
#[derive(Clone, Debug, Default)]
pub struct TSurfaceCoverInfo {
    /// Property 0x09c2aef0 (float).
    pub extent: f32,
    /// Zero: `ReadTextureInfo` does not write it.
    pub reserved: u32,
    /// Five `ResponseCurve` values, properties 0x09c2aef3 + i.
    pub curves: [ResponseCurve; 5],
    /// Per curve: `(u32)(long)ceilf(last x * 0.0625f)`.
    pub spread: [u32; 5],
    /// The last x of each curve.
    pub last_x: [f32; 5],
}

/// Brush description, stored in the brush description map. Only `BeginBrushScrub` and `BrushRadius` are read from it.
#[derive(Clone, Debug, Default)]
pub struct TBrushDescription {
    /// Passed as the sound's second argument in `BeginBrushScrub`.
    pub scrub_arg: u32,
    /// The angle turns at each application (`ApplyBrushComponents`; 0 keeps the turning angle at
    /// 0).
    pub turn_steps: u8,
    /// The angle step (`ApplyBrushComponents`).
    pub angle_step: f32,
    /// A list of floats: the radius per `brush_index` of the terrain (`BrushRadius`).
    pub radii: Vec<f32>,
    /// A list of the components (`ApplyBrushComponents` walks the list).
    pub components: Vec<Rc<TBrushInfo>>,
    /// The cost per application, per `brush_index` of the terrain (property 0x8a020101,
    /// `ReadBrushWholeProperties`; `GetCostPerBrushApplication`).
    pub costs: [f32; 5],
    /// What `GetUIElementsForBrush` copies (`ReadBrushUIProperties`).
    pub ui: TerrainUIElementsForBrush,
    /// The sound used when scrubbing (`BeginBrushScrub`).
    pub scrub_sound: u32,
    /// Sound ID posted at the end of a brush scrub.
    pub end_sound: u32,
    /// The turning angle and the stroke direction (`ApplyBrushComponents`), the two angles a
    /// component picks by its `angle_index`.
    pub turn_angle: f32,
    pub stroke_angle: f32,
}

/// Global containers built at startup, in order. All start empty.
pub struct TerrainStatics {
    /// Texture randomization grid sizes.
    pub texture_randomization_grid_size: Vec<u32>,
    /// Texture family member for each grid: five vectors of unsigned shorts.
    pub texture_family_member_for_grid: [Vec<u16>; 5],
    /// Textures used per terrain type: one list of unsigned ints.
    pub textures_used_in_terrain_type: [LinkedList<u32>; 1],
    /// Surface cover textures, keyed by unsigned int. The map's max load factor is 1.0.
    pub surface_cover_textures: UnorderedMap<u32, TSurfaceCoverInfo>,
    /// Per-terrain-type tuning tables, from max normal terrain height through typical brush angle increment: seven float vectors in this order.
    pub max_normal_terrain_height: Vec<f32>,
    pub min_regular_ht_factor: Vec<f32>,
    pub max_regular_ht_factor: Vec<f32>,
    pub min_mountain_ht_factor: Vec<f32>,
    pub max_mountain_ht_factor: Vec<f32>,
    pub sea_level_change_due_to_water_slider: Vec<f32>,
    pub typical_brush_angle_increment: Vec<f32>,
    /// Flow steps per water erosion brush application.
    pub num_flow_steps_per_water_erosion_brush_application: Vec<u32>,
    /// Brush descriptions, keyed by unsigned int in an ordered map.
    pub brush_description_map: BTreeMap<u32, TBrushDescription>,
    /// Response curve mapping height difference to edge reconciliation smoothing radius, default-constructed.
    pub edge_reconcilliation_smoothing_radius_vs_height_diff: ResponseCurve,
}

impl TerrainStatics {
    fn new() -> Self {
        Self {
            texture_randomization_grid_size: Vec::new(),
            texture_family_member_for_grid: Default::default(),
            textures_used_in_terrain_type: Default::default(),
            surface_cover_textures: UnorderedMap::new(),
            max_normal_terrain_height: Vec::new(),
            min_regular_ht_factor: Vec::new(),
            max_regular_ht_factor: Vec::new(),
            min_mountain_ht_factor: Vec::new(),
            max_mountain_ht_factor: Vec::new(),
            sea_level_change_due_to_water_slider: Vec::new(),
            typical_brush_angle_increment: Vec::new(),
            num_flow_steps_per_water_erosion_brush_application: Vec::new(),
            brush_description_map: BTreeMap::new(),
            edge_reconcilliation_smoothing_radius_vs_height_diff: ResponseCurve::new(),
        }
    }
}

thread_local! {
    /// Unlike the original game, which keeps these as process globals, this is per thread (only the
    /// game thread touches them, as in the original), built at first use.
    static STATICS: RefCell<TerrainStatics> = RefCell::new(TerrainStatics::new());
}

/// Access to the containers above.
pub fn with_statics<R>(f: impl FnOnce(&mut TerrainStatics) -> R) -> R {
    STATICS.with(|s| f(&mut s.borrow_mut()))
}

/// Shared random generator for the terrain module. [`static_init`] seeds it; if that was never called, the first use seeds it from the wall clock.
#[cfg(not(test))]
static RAND: Mutex<Option<Random>> = Mutex::new(None);

#[cfg(not(test))]
fn with_rand_slot<R>(f: impl FnOnce(&mut Option<Random>) -> R) -> R {
    f(&mut RAND.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

// The unit tests run in parallel threads, each its own game: one generator per thread, as the statics above, so a
// test that checks the generator's state does not see the draws of another test.
#[cfg(test)]
thread_local! {
    static RAND: RefCell<Option<Random>> = const { RefCell::new(None) };
}

#[cfg(test)]
fn with_rand_slot<R>(f: impl FnOnce(&mut Option<Random>) -> R) -> R {
    RAND.with(|r| f(&mut r.borrow_mut()))
}

/// Runs `f` with exclusive access to the shared generator. Calls are sequential.
pub fn with_s_rand<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    with_rand_slot(|g| f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RAND_SEED_XOR)))))
}

/// Static initialiser. Header constants are defined once with their types, not per file, and this sets up the terrain type names and empty rectangle constants.
/// It then seeds the shared generator with the local time counted as a program-start generator's ([`static_random_seed`]), `XORed` with [`RAND_SEED_XOR`]. If the date's julian day is 0, only the XOR is used.
/// Last, it creates the empty containers of [`TerrainStatics`], each registered for destruction at exit.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RAND_SEED_XOR);
    with_rand_slot(|g| *g = Some(Random::new(seed)));
    with_statics(|s| *s = TerrainStatics::new());
}

/// Exit-time destructor for the terrain type names. The names are `&'static str` here, so there is nothing to free.
pub fn global_array_dtor() {}

/// Exit-time destructor: frees the five texture family member vectors, last to first.
pub fn global_array_dtor_37() {
    with_statics(|s| {
        for v in s.texture_family_member_for_grid.iter_mut().rev() {
            *v = Vec::new();
        }
    });
}

/// Exit-time destructor: clears the textures-used list for the first terrain type.
pub fn global_array_dtor_39() {
    with_statics(|s| s.textures_used_in_terrain_type[0].clear());
}

// Brush functions for the terrain and the vertex helpers they use.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use av_iface::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

use crate::surface_water::{SurfaceWater, TWaterInfo};

/// One terrain vertex (the `vertices` list of the terrain). repr(C):
/// `DoLighting` hands the manager raw pointers into the records.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct TVertex {
    pub altitude: f32,
    /// Not touched by the brush functions. The last word holds the first four bytes of the colour record the
    /// lighting writes ([`Self::colour_record`]).
    pub normal_and_color: [u32; 4],
    /// The last two bytes of the colour record the lighting writes: the haze colour's green and blue.
    pub unknown_14: u16,
    /// Three (land type, ratio) pairs (`ClearSurfaceTextures` zeroes each pair).
    pub land: [[u16; 2]; 3],
    /// Flags: 0x4 shore cliff, 0x20/0x40 hidden even/odd triangle, 0x200 covered by a lot base
    /// texture (`GetTerrainCellFlags` bit 2), 0x400 volcanic ash, 0x800 flipped cliff
    /// triangulation, 0x1000/0x2000 internal/external flip, 0x4000 locked.
    pub flags: u16,
}

impl TVertex {
    /// The 36 bytes of the original's record.
    pub fn to_bytes(&self) -> [u8; 36] {
        let mut b = [0u8; 36];
        b[0..4].copy_from_slice(&self.altitude.to_le_bytes());
        for k in 0..4 {
            b[4 + 4 * k..8 + 4 * k].copy_from_slice(&self.normal_and_color[k].to_le_bytes());
        }
        b[0x14..0x16].copy_from_slice(&self.unknown_14.to_le_bytes());
        for k in 0..3 {
            b[0x16 + 4 * k..0x18 + 4 * k].copy_from_slice(&self.land[k][0].to_le_bytes());
            b[0x18 + 4 * k..0x1a + 4 * k].copy_from_slice(&self.land[k][1].to_le_bytes());
        }
        b[0x22..0x24].copy_from_slice(&self.flags.to_le_bytes());
        b
    }

    /// The colour record the lighting manager writes, record bytes 0x10 to 0x15: the diffuse colour (red, green,
    /// blue) and the haze colour (red, green, blue) the untextured pass draws.
    #[must_use]
    pub fn colour_record(&self) -> [u8; COLOUR_RECORD_BYTES] {
        let [r, g, b, haze_r] = self.normal_and_color[3].to_le_bytes();
        let [haze_g, haze_b] = self.unknown_14.to_le_bytes();
        [r, g, b, haze_r, haze_g, haze_b]
    }

    /// Stores the colour record the lighting manager wrote ([`Self::colour_record`]).
    pub fn set_colour_record(&mut self, record: [u8; COLOUR_RECORD_BYTES]) {
        let [r, g, b, haze_r, haze_g, haze_b] = record;
        self.normal_and_color[3] = u32::from_le_bytes([r, g, b, haze_r]);
        self.unknown_14 = u16::from_le_bytes([haze_g, haze_b]);
    }

    /// The alpha the surface drawing gives `texture` at this vertex: the low byte of the ratio of the first layer
    /// holding it, scanning the three layers in order and stopping after the first empty one (texture 0, which
    /// itself matches texture 0); 0 when no layer up to there holds it.
    #[must_use]
    pub fn texture_alpha(&self, texture: u32) -> u8 {
        for [layer_texture, ratio] in self.land {
            let layer_texture = u32::from(layer_texture);
            if layer_texture == texture {
                return ratio.trunc::<u8>();
            }
            if layer_texture == 0 {
                break;
            }
        }
        0
    }
}

/// The bytes of a vertex's colour record ([`TVertex::colour_record`]).
pub const COLOUR_RECORD_BYTES: usize = 6;

/// Per-vertex cliff info: seven 4-byte fields (28 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TCliffVertInfo {
    /// The neighbouring sea vertex.
    pub sea: i32,
    /// The shore vertex.
    pub vert: i32,
    /// The five vertices inland, on the line from the sea.
    pub line: [i32; 5],
}

/// Volcanic ash region: one entry of the volcanic ash region list (24 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TVolcanicAshRegion {
    pub rect: GridRect<i32>,
    /// Age (`SprayVolcanicAsh` divides it by the volcanic ash life time).
    pub age: u32,
    /// `SprayVolcanicAsh` clears it when the region is covered.
    pub coverage: u32,
}

/// Decal map entry: the value type of the decal map.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TDecalMapEntry {
    pub count: u32,
    pub trailing_4: u32,
}

/// The brush data that `TBrushContext` points to, read by the brush functions.
#[derive(Clone, Debug, Default)]
pub struct TBrushInfo {
    /// The brush texture's instance (type [`BRUSH_TEXTURE_TYPE`], group
    /// [`BRUSH_TEXTURE_GROUP`]); 0 = no texture.
    pub texture_instance: u32,
    /// The component: 0 raise/lower, 1 flora, 2 smoothen, 3 paint, 4 effect, 5 level,
    /// 6 water erosion, 7 volcano ash, 8 lake bed, 9 rain, 10 spring (`ApplyBrushComponents`).
    pub component: i32,
    /// The texture resource, loaded at the first application; here the buffer info the resource
    /// returns.
    pub texture: RefCell<Option<Rc<BrushTexture>>>,
    /// Which angle of the brush context `GetTextureValue` uses.
    pub angle_index: u32,
    /// A list of floats, per level (`GetTextureValue`).
    pub texture_values: Vec<f32>,
    /// A list of floats, per level (`BrushFnLakeBed` reads its begin pointer).
    pub lake_bed_values: Vec<f32>,
    /// The neutral value of the brush context's `vertex_value`.
    pub neutral_value: u8,
    /// Most decals/effects per vertex.
    pub max_decals_per_vertex: u32,
    pub texture_instance_id: u32,
    pub rotation_range: f32,
    pub effect_type_id: u32,
    pub effect_group_id: u32,
}

/// Context passed to each brush function.
#[derive(Clone, Debug, Default)]
pub struct TBrushContext {
    /// The brush center in world units.
    pub center_x: f32,
    pub center_y: f32,
    pub start_x_bits: u32,
    pub start_z_bits: u32,
    /// The brush level (index into `TBrushInfo::texture_values` / `lake_bed_values`).
    pub brush_level: i32,
    /// The value under the vertex (`ApplyBrushAtLocation` stores the texel here).
    pub vertex_value: u8,
    /// Strength.
    pub strength: f32,
    /// Target altitude (level and lake bed brushes).
    pub target_altitude: f32,
    pub desc: Option<Rc<TBrushInfo>>,
    /// The brush parameters (`ApplyBrushComponents`). Unlike the original game, this is a copy
    /// taken per component, not a pointer.
    pub params: av_iface::TerrainBrushParameters,
    /// The brush description: its turning angle and stroke direction, what the brush functions
    /// read through it (copied per component).
    pub desc_angles: [f32; 2],
}

/// Signature of brush functions: an int and a brush context, returning a bool.
pub type BrushFn = fn(&Terrain, i32, &TBrushContext) -> bool;

/// The part of the texture buffer info that `ApplyBrushAtLocation` reads: the width, the height and
/// the texels it points to.
#[derive(Clone, Debug, Default)]
pub struct BrushTexture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The Terrain statics these functions read, with the values the binary starts with
/// (`d` symbols; the terrain exemplar may change them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainTunables {
    /// Maximum beach width.
    pub max_beach_width: i32,
    /// Shore cliff height constants (minimum and maximum).
    pub min_shore_cliff_ht: f32,
    pub max_shore_cliff_ht: f32,
    /// Shore cliff size constants (minimum and maximum).
    pub min_shore_cliff_size: i32,
    pub max_shore_cliff_size: i32,
    /// Minimum shore cliff candidate height sum.
    pub min_shore_cliff_candidate_ht_sum: f32,
    /// Maximum and minimum terrain height constants.
    pub max_terrain_height: f32,
    pub min_terrain_height: f32,
    /// Diagonal and cross height difference thresholds.
    pub diagonal_ht_diff_threshold: f32,
    pub cross_ht_diff_threshold: f32,
    /// Volcanic ash lifetime.
    pub volcanic_ash_life_time: u32,
    /// Maximum normal Y value for a cliff.
    pub max_normal_y_for_cliff: f32,
    /// Minimum number of cells in a useful flat area.
    pub min_cells_in_useful_flat_area: i32,
    /// Minimum and maximum terrace altitude factors.
    pub min_terrace_altitude_factor: f32,
    pub max_terrace_altitude_factor: f32,
    /// Maximum height change factor for flattening.
    pub max_ht_change_to_flatten_factor: f32,
    /// Auto flat area edge smoothing radius and smoothing pass count, applied after auto-flattening.
    pub auto_flat_area_edge_smoothening_radius: i32,
    pub num_smoothing_passes_after_auto_flattening: i32,
    /// Wind erosion factor. Zero until the terrain exemplar sets it.
    pub wind_erosion_factor: f32,
    /// Image import scale factor.
    pub image_import_scale_factor: f32,
    /// Amount by which sea level is raised or lowered.
    pub sea_raise_lower_amount: f32,
}

impl Default for TerrainTunables {
    fn default() -> Self {
        Self {
            max_beach_width: 4,
            min_shore_cliff_ht: 40.1,
            max_shore_cliff_ht: 50.1,
            min_shore_cliff_size: 4,
            max_shore_cliff_size: 70,
            min_shore_cliff_candidate_ht_sum: 15.0,
            max_terrain_height: 200.0,
            min_terrain_height: 5.0,
            diagonal_ht_diff_threshold: 22.624,
            cross_ht_diff_threshold: 16.0,
            volcanic_ash_life_time: 10_000_000,
            max_normal_y_for_cliff: 0.3,
            min_cells_in_useful_flat_area: 401,
            min_terrace_altitude_factor: 0.1,
            max_terrace_altitude_factor: 0.6,
            max_ht_change_to_flatten_factor: 0.1,
            auto_flat_area_edge_smoothening_radius: 4,
            num_smoothing_passes_after_auto_flattening: 3,
            wind_erosion_factor: 0.0,
            image_import_scale_factor: 1.5,
            sea_raise_lower_amount: 20.0,
        }
    }
}

thread_local! {
    static TUNABLES: Cell<TerrainTunables> = Cell::new(TerrainTunables::default());
}

/// The current Terrain tunables.
pub fn tunables() -> TerrainTunables {
    TUNABLES.with(std::cell::Cell::get)
}

/// Replaces the Terrain tunables (the terrain exemplar's values).
pub fn set_tunables(t: TerrainTunables) {
    TUNABLES.with(|c| c.set(t));
}

/// Per-direction X and Z step offsets for the eight neighbouring vertices.
pub const K_X_INCREMENT: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
pub const K_Z_INCREMENT: [i32; 8] = [0, -1, -1, -1, 0, 1, 1, 1];

/// Texture id used for volcanic ash.
pub const K_VOLCANIC_ASH_TEXTURE: u32 = 224;

/// Radius returned for a brush that has no entry in the brush description table.
pub const BRUSH_RADIUS_DEFAULT: f32 = f32::from_bits(BRUSH_RADIUS_DEFAULT_BITS);
const BRUSH_RADIUS_DEFAULT_BITS: u32 = 0x4200_0000; // 32.0

/// `cvttss2si` to 32 bits: out of range and NaN give 0x80000000.
fn f2i(x: f32) -> i32 {
    if x.is_nan() || x >= 2_147_483_648.0 || x < -2_147_483_648.0 { i32::MIN } else { x.trunc_sat::<i32>() }
}

/// `cvttss2si` to 64 bits.
fn f2l(x: f32) -> i64 {
    if x.is_nan() || x >= 9.223_372e18 || x < -9.223_372e18 { i64::MIN } else { x.trunc_sat::<i64>() }
}

/// Computes sine and cosine together. This is a bit-for-bit transcription of the `x86_64` libm routine, validated in `framework::x86_libm`.
fn sincosf(a: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(a)
}

/// Element k of the water info array, at base + 8 + 4 * k (`BrushFnRain` indexes from base + 8 by a
/// value read from the surface water).
fn water_slot(w: &mut TWaterInfo, k: i32) -> &mut f32 {
    match k {
        0 => &mut w.level_a,
        1 => &mut w.level_b,
        2 => &mut w.velocity.x,
        3 => &mut w.velocity.y,
        4 => &mut w.velocity.z,
        5 => &mut w.sediment,
        _ => panic!("tWaterInfo+8+4*{k}: outside the record"),
    }
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay builds its content
    /// ([`with_giant_replay_defer_terrain`]).
    static PORT_GIANT_REPLAY_DEFER_TERRAIN: Cell<bool> = const { Cell::new(false) };
}

/// This exists only in Avenue: runs `f` as a giant city's first-open replay. While it runs, an altitude edit made
/// while texture updates are accumulated only joins the accumulated rectangle; stopping the accumulation then posts
/// one terrain edit, water and redisplay notification over the union of the edits
/// ([`Terrain::redisplay_terrain_rect`], [`Terrain::stop_accumulating_texture_updates_with`]). A converted city's
/// replay levels the ground under thousands of lots, and notifying every listener for each one cost seconds. Every
/// other accumulation (a brush stroke, an earthquake, a lava flow) notifies per edit, as the original does. The switch
/// goes back to what it was when `f` returns or unwinds.
pub fn with_giant_replay_defer_terrain<R>(f: impl FnOnce() -> R) -> R {
    /// Puts the switch back on drop, so a panicking replay never leaves it on for the city played next.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_DEFER_TERRAIN.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_DEFER_TERRAIN.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether accumulated altitude edits are notified once at the end: inside
/// [`with_giant_replay_defer_terrain`], and never in deterministic runs.
pub fn giant_replay_defer_terrain() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_DEFER_TERRAIN.with(Cell::get)
}

/// The largest altitude magnitude, in meters, a terrain edit may set. Far above any real terrain, it only stops infinite or corrupt values from reaching the vertex grid.
pub const MAX_TERRAIN_ALTITUDE: f32 = 32768.0;

/// Validates an altitude to set: `None` for NaN, otherwise the value limited to `-MAX_TERRAIN_ALTITUDE..=MAX_TERRAIN_ALTITUDE`. Altitudes inside that range are returned unchanged.
fn clamp_terrain_altitude(h: f32) -> Option<f32> {
    if h.is_nan() { None } else { Some(h.clamp(-MAX_TERRAIN_ALTITUDE, MAX_TERRAIN_ALTITUDE)) }
}

/// Terrain (sizeof 0x280). Only the members these functions use; offsets in the comments.
#[derive(Default)]
pub struct Terrain {
    // The reference count: not kept (com_class! below; the last Release has no side effect).
    /// Optional shared handle to the water-surface object.
    pub surface_water: RefCell<Option<Rc<SurfaceWater>>>,
    /// The cell count in x and in z (signed in `PadRectangle`, unsigned elsewhere).
    pub cell_count_x: Cell<i32>,
    pub cell_count_z: Cell<i32>,
    /// Vertices per row, and the number of rows.
    pub vert_count_x: Cell<u32>,
    pub vert_count_z: Cell<u32>,
    /// World size in x and z.
    pub world_size_x: Cell<f32>,
    pub world_size_z: Cell<f32>,
    /// One entry per terrain vertex.
    pub vertices: RefCell<Vec<TVertex>>,
    /// The sea's height.
    pub sea_level: Cell<f32>,
    /// Index offset of each of the eight neighbours (kXIncrement/kZIncrement order).
    pub neighbor_offsets: Cell<[i32; 8]>,
    /// Index of the brush radius and of the surface cover curves.
    pub brush_index: Cell<i32>,
    /// `city->GetWeatherSimulator()` (Init).
    pub weather_sim: RefCell<Option<Rc<dyn WeatherSimulatorInterface>>>,
    /// `city->GetFloraSimulator()` (Init).
    pub flora_sim: RefCell<Option<Rc<dyn FloraSimulatorInterface>>>,
    /// The flora brush's type count (`InitFloraBrushInfo`).
    pub flora_type_count: Cell<u32>,
    /// A list of unsigned integers: the flora types of the flora brush (`InitFloraBrushInfo`).
    pub flora_types: RefCell<Vec<u32>>,
    /// The last cell in x and z (Init; `CalculateNormalsAndAssignCliffTextures` clamps to them).
    pub last_cell_x: Cell<u32>,
    pub last_cell_z: Cell<u32>,
    /// The whole terrain's vertex rectangle (`RedisplayTerrain`'s argument).
    pub terrain_rect: Cell<GridRect<i32>>,
    /// How many vertices the terrain has.
    pub vertex_count: Cell<u32>,
    /// The lowest and the highest height.
    pub min_height: Cell<f32>,
    pub max_height: Cell<f32>,
    /// Set by `CreateFromGrayScaleImage`.
    pub created_from_image: Cell<bool>,
    /// Starts as kEmptyRect in the constructor: the rectangle `ComputeWaterProximityValues`
    /// accumulates until it covers 100 vertices.
    pub proximity_rect: Cell<GridRect<i32>>,
    /// Per row of vertices, the distance to the water: zero on water, otherwise a flood-fill distance.
    pub water_proximity: RefCell<Vec<Vec<u8>>>,
    /// Set to 1 in the constructor.
    pub water_surface_display_state: Cell<u8>,
    /// The water levels `SaveWaterLevelsInTempArray` keeps (one float per vertex).
    pub water_levels_temp: RefCell<Vec<f32>>,
    /// The terrain view (`DoPostCityInit`).
    pub terrain_view: RefCell<Option<Rc<RefCell<crate::terrain_view3_d::TerrainView3D>>>>,
    /// A list of vectors: the two face normals per cell of two rows
    /// (`CalculateNormalsAndAssignCliffTextures` swaps them row by row).
    pub normals_a: RefCell<Vec<Vector3>>,
    pub normals_b: RefCell<Vec<Vector3>>,
    /// A list of volcanic ash regions. Unlike the original game, this is a Vec kept in list order.
    pub volcanic_ash_regions: RefCell<Vec<TVolcanicAshRegion>>,
    /// A map from unsigned integers to decal map entries.
    pub decal_map: RefCell<BTreeMap<u32, TDecalMapEntry>>,
    /// Current terrain type, set through the terrain-type setter.
    pub terrain_type: Cell<i32>,
    /// The water wave (`UpdateWaveProducers`, `TryToCreateWaveProducerForShore`).
    pub water_wave: RefCell<Option<Rc<crate::water_wave::SteWaterWave>>>,
    /// Set between starting and stopping accumulation of texture updates.
    pub is_accumulating_texture_updates: Cell<bool>,
    /// The accumulated texture update rect (kEmptyRect values while accumulating).
    pub accumulated_texture_rect: Cell<GridRect<i32>>,
    /// This exists only in Avenue: whether an altitude or a water edit was coalesced inside a giant city's replay
    /// ([`with_giant_replay_defer_terrain`]) while texture updates were accumulated, and the union of those edits'
    /// flags, so stopping the accumulation posts one terrain edit and water notification for all of them.
    accumulated_altitudes_changed: Cell<bool>,
    accumulated_water_changed: Cell<bool>,
    accumulated_edit_flags: Cell<u32>,
    /// The eight brush angles set up when brush parameters are initialised.
    pub brush_params: Cell<[f32; 8]>,
    /// Whether the terrain has been initialised.
    pub initialized: Cell<bool>,
    /// Result of the last load.
    pub loaded: Cell<bool>,
    /// The third float of the misc terrain data (Save/LoadMiscTerrainData, after `min_height` and
    /// `max_height`).
    pub misc_terrain_value: Cell<f32>,
    /// Set to 1 once a flood has started.
    pub flood_started: Cell<u8>,
    /// Cached count of water vertices.
    pub number_of_water_vertices_f108: Cell<i32>,
    /// The terrain view as a COM object. This is what gets serialised and read back. Whoever creates the view sets it through `terrain_view`.
    pub terrain_view_com: RefCell<Option<Rc<crate::terrain_view3_d::TerrainView3DCom>>>,
    /// The flood rectangle of `StartFlood`, and its step counter.
    pub flood_rect: Cell<GridRect<i32>>,
    pub flood_step: Cell<i32>,
    /// The terrain itself, for its MessageTarget2Interface face (this+8): set by whoever creates it in
    /// an `Rc` (`Rc::new_cyclic`). Not a member of the original.
    pub me: RefCell<std::rc::Weak<Terrain>>,
    /// Shared pointer to the city (Init, `AddRef`'d).
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Shared pointer to the simulator (Init: AddAgent(the terrain, 6, "cSTETerrain", 2)).
    pub simulator: RefCell<Option<Rc<dyn SimulatorInterface>>>,
    /// Set to 1 once the view is initialized (`DoPostCityInit`), 0 in Shutdown.
    pub view_initialized: Cell<u8>,
    /// The view's water ripple object, with an added reference.
    pub water_ripple: RefCell<Option<Rc<crate::water_ripple::WaterRippleEffect>>>,
    /// The view's overlay manager (slot 0), with an added reference.
    pub overlay_manager: RefCell<Option<Rc<crate::overlay_manager::OverlayManager>>>,
    /// Whether post-city-init has already run. Set first thing so the work runs only once.
    pub post_city_init_done: Cell<bool>,
    /// `city->GetEffectsManager()` (Init, `AddRef`'d).
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// Ticks elapsed since the water proximity values were last recomputed.
    pub ticks_since_proximity: Cell<u32>,
    /// The animation ticks seen while the view exists, up to 2 (`DoAnimationTick`).
    pub animation_ticks: Cell<u32>,
    /// `city->GetCitySizeType()` (Init), the index into kMaxNormalTerrainHeight.
    pub city_size_type: Cell<i32>,
    /// 2 * `cell_count_x`, and 2 * `cell_count_x` - 1 (Init).
    pub double_cell_count_x: Cell<u32>,
    pub double_cell_count_x_minus_1: Cell<i32>,
    /// kWaterProximityRangeFactor * 64 clamped to 0..255 (Init).
    pub water_proximity_range: Cell<u8>,
    /// Triangle grid iterator state: a flag set to 1 on init, and a step of 16 set in init.
    pub triangle_grid_iterator: Cell<[i32; 2]>,
    /// This exists only in Avenue: the terrain was built by [`Terrain::new_render_only`] for a neighbouring city of
    /// the region. It is drawn, never simulated, and holds no game service.
    pub render_only: Cell<bool>,
    /// This exists only in Avenue: the moisture a render-only terrain's surface cover reads in place of the weather
    /// simulator's.
    pub render_moisture: RefCell<Option<MoistureLookup>>,
    /// This exists only in Avenue: the neighbouring cities' altitudes just past the edges, which the normal pass
    /// counts at the edge vertices ([`TerrainApron`]). Never set in deterministic runs.
    pub seam_apron: RefCell<Option<TerrainApron>>,
    /// This exists only in Avenue: the open city's edge vertices next to a neighbour's cell, lit with the normals of
    /// one terrain spanning both cities, by vertex index. They are drawn in place of the stored colours while the
    /// horizon is drawn ([`Self::drawn_seam_colour`]); the stored colours stay the original's. `None` until the edges
    /// are lit for the current apron ([`Self::light_seam_edges`]).
    pub seam_colours: RefCell<Option<BTreeMap<usize, [u8; COLOUR_RECORD_BYTES]>>>,
}

impl Terrain {
    fn water(&self) -> Rc<SurfaceWater> {
        self.surface_water.borrow().clone().expect("cSTETerrain+0x38 (cSTESurfaceWater)")
    }

    /// Lowers vertex `i` by `amount`. Locked vertices (flag 0x4000) are left unchanged. Height clamps at the minimum terrain height. Water depth is sea level minus altitude.
    pub fn lower_vertex(&self, i: u32, amount: f32) {
        let i = i as usize;
        let h = {
            let mut v = self.vertices.borrow_mut();
            if v[i].flags & 0x4000 != 0 {
                return;
            }
            let mut h = v[i].altitude - amount;
            v[i].altitude = h;
            let min = tunables().min_terrain_height;
            if min > h {
                v[i].altitude = min;
                h = min;
            }
            h
        };
        self.water().water.borrow_mut()[i].depth = self.sea_level.get() - h;
    }

    /// Raises vertex `i` by `amount`.
    pub fn raise_vertex(&self, i: u32, amount: f32) {
        let i = i as usize;
        let h = {
            let mut v = self.vertices.borrow_mut();
            if v[i].flags & 0x4000 != 0 {
                return;
            }
            let mut h = amount + v[i].altitude;
            v[i].altitude = h;
            let max = tunables().max_terrain_height;
            if h > max {
                v[i].altitude = max;
                h = max;
            }
            h
        };
        self.water().water.borrow_mut()[i].depth = self.sea_level.get() - h;
    }

    /// Adds `strength / 10` to the water record's float value for vertex `i` (rain brush).
    pub fn brush_fn_rain(&self, i: i32, ctx: &TBrushContext) -> bool {
        let d = ctx.desc.as_ref().expect("tBrushContext+0x20");
        if ctx.vertex_value == d.neutral_value {
            return false;
        }
        let add = ctx.strength / 10.0;
        let sw = self.water();
        let k = sw.current_level.get();
        let mut w = sw.water.borrow_mut();
        let s = water_slot(&mut w[i64::from(i).wrap::<usize>()], k);
        *s += add;
        false
    }

    /// Adds land type `ty` to vertex `i` with coverage `x`. The ratio is `(x * 255 + 1)` as an integer. A free slot, or a slot already holding this type, keeps the larger ratio. Otherwise the smallest ratio is replaced when the new one is larger.
    pub fn add_land_type_at_vertex(&self, i: u32, ty: u16, x: f32) {
        add_land_type(&mut self.vertices.borrow_mut()[i as usize].land, ty, x);
    }

    /// Inserts texture `tex` into the sorted list for terrain type `ty`, skipping duplicates.
    pub fn add_to_terrain_type_texture_list(ty: i32, tex: u32) {
        with_statics(|s| {
            let list = &mut s.textures_used_in_terrain_type[i64::from(ty).wrap::<usize>()];
            let mut v: Vec<u32> = list.iter().copied().collect();
            let at = v.iter().position(|&e| e >= tex).unwrap_or(v.len());
            if at < v.len() && v[at] == tex {
                return;
            }
            v.insert(at, tex);
            *list = v.into_iter().collect();
        });
    }

    /// Adds a volcanic ash region. It is merged (union of bounds) with every overlapping existing region, which are removed, and the result is appended. The age field is set and the field after it is zeroed rather than left uninitialised.
    pub fn add_volcanic_ash_region(&self, r: &mut GridRect<i32>) {
        if r.x1 > r.x2 || r.y1 > r.y2 {
            return;
        }
        let mut acc = TVolcanicAshRegion { rect: *r, age: 0, coverage: 0 };
        let mut list = self.volcanic_ash_regions.borrow_mut();
        let mut i = 0;
        while i < list.len() {
            let g = list[i].rect;
            if g.x2 >= acc.rect.x1 && g.x1 <= acc.rect.x2 && g.y2 >= acc.rect.y1 && g.y1 <= acc.rect.y2 {
                let a = acc.rect;
                acc.rect = GridRect { x1: a.x1.min(g.x1), y1: a.y1.min(g.y1), x2: a.x2.max(g.x2), y2: a.y2.max(g.y2) };
                list.remove(i);
            } else {
                i += 1;
            }
        }
        list.push(acc);
    }

    /// If the land type ratios in the rectangle sum to 251 or more, scales them so they sum to 250 (`ratio * 250 / sum`).
    pub fn adjust_land_type_ratios(&self, r: &GridRect<i32>) {
        let w = self.vert_count_x.get().cast_signed();
        let mut v = self.vertices.borrow_mut();
        let mut y = r.y1;
        if y > r.y2 {
            return;
        }
        loop {
            let mut x = r.x1;
            if x <= r.x2 {
                let mut idx = i64::from(w.wrapping_mul(y).wrapping_add(x)).wrap::<usize>();
                loop {
                    let s = &mut v[idx].land;
                    let mut sum: u32 = 0;
                    for sk in s.iter() {
                        if sk[0] == 0 {
                            break;
                        }
                        sum = sum.wrapping_add(u32::from(sk[1]));
                    }
                    if sum >= 251 {
                        for sk in s.iter_mut() {
                            if sk[0] == 0 {
                                break;
                            }
                            sk[1] = ((u32::from(sk[1]) * 250) / sum).trunc::<u16>();
                        }
                    }
                    idx = idx.wrapping_add(1);
                    let more = x < r.x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = y < r.y2;
            y += 1;
            if !more {
                break;
            }
        }
    }

    /// Returns the first of the four cross neighbours that lies below sea level, or -1 if none. The row is `i` divided by the row width.
    pub fn get_neighboring_sea_vertex(&self, i: i32) -> i32 {
        let w = self.vert_count_x.get();
        let h = self.vert_count_z.get();
        let x = (i.cast_unsigned()) % w;
        let z = (i.cast_unsigned()) / h;
        let v = self.vertices.borrow();
        for k in [0usize, 2, 4, 6] {
            let nx = (K_X_INCREMENT[k].cast_unsigned()).wrapping_add(x);
            if w > nx {
                let nz = (K_Z_INCREMENT[k].cast_unsigned()).wrapping_add(z);
                if h > nz {
                    let n = nz.wrapping_mul(w).wrapping_add(nx).cast_signed();
                    if self.sea_level.get() > v[i64::from(n).wrap::<usize>()].altitude {
                        return n;
                    }
                }
            }
        }
        -1
    }

    /// Creates a shore cliff over the sea. Draws a height between the minimum and maximum shore cliff heights. Then, for each vertex (up to the maximum shore cliff size), draws a gaussian (mean 0, sigma 2) and five uniform values in (-8, 8).
    pub fn create_shore_cliff(&self, cliff: &[TCliffVertInfo]) {
        let t = tunables();
        let sea = f64::from(self.sea_level.get());
        let r0 = with_s_rand(|r| {
            r.random_double_range_uniform(f64::from(t.min_shore_cliff_ht), f64::from(t.max_shore_cliff_ht))
        });
        let n = cliff.len().trunc::<i32>();
        let max = t.max_shore_cliff_size;
        let m = if (max.cast_unsigned()) < (n.cast_unsigned()) { max } else { n };
        if m <= 0 {
            return;
        }
        let top = (r0 + sea).to_f32_lossy();
        for info in &cliff[..m.wrap::<usize>()] {
            let alt = {
                let mut v = self.vertices.borrow_mut();
                v[i64::from(info.sea).wrap::<usize>()].flags |= 4;
                v[i64::from(info.vert).wrap::<usize>()].flags |= 4;
                v[i64::from(info.vert).wrap::<usize>()].altitude
            };
            let g = with_s_rand(|r| r.random_double_range_gaussian(0.0, 2.0)).to_f32_lossy();
            let h = if alt > top { g + top } else { top - g };
            self.set_altitude(info.vert, h);
            let hd = f64::from(h);
            for &p in &info.line {
                let u = with_s_rand(|r| r.random_double_range_uniform(-8.0, 8.0));
                self.set_altitude(p, (u + hd).to_f32_lossy());
            }
        }
    }

    /// For each shore vertex, examines the line of five vertices inland from its sea neighbour. Runs whose height sum exceeds the minimum candidate sum and are longer than the minimum shore cliff size become cliffs. Returns true if any cliff was made.
    pub fn analyze_shore_and_create_cliffs(&self, shore: &VecDeque<i32>) -> bool {
        let n = shore.len().trunc::<i32>();
        let t = tunables();
        if t.min_shore_cliff_size > n {
            return false;
        }
        let mut run: Vec<TCliffVertInfo> = Vec::new();
        let mut made = false;
        // The bound is the count the caller computed, not the length of `shore`.
        #[allow(clippy::needless_range_loop, reason = "the bound is the caller's count, not the length of shore")]
        for k in 0..n.max(0).wrap::<usize>() {
            let vert = shore[k];
            let sea_vert = self.get_neighboring_sea_vertex(vert);
            let mut info = TCliffVertInfo { sea: sea_vert, vert: vert, line: [0; 5] };
            let step = vert.wrapping_sub(sea_vert);
            let sea = self.sea_level.get();
            let alt0 = self.vertices.borrow()[i64::from(vert).wrap::<usize>()].altitude;
            let mut sum = alt0 - sea;
            let w = self.vert_count_x.get().cast_signed();
            let h = self.vert_count_z.get();
            let mut p = i64::from(vert).wrapping_add(i64::from(step));
            let mut at = vert.wrapping_shl(1).wrapping_sub(sea_vert);
            let mut j: i64 = -1;
            let mut pushed = false;
            loop {
                info.line[(j + 1).wrap::<usize>()] = at;
                if h <= (at.cast_unsigned()) / (w.cast_unsigned()) {
                    break;
                }
                let a = self.vertices.borrow()[p.wrap::<usize>()].altitude;
                if sea > a {
                    break;
                }
                let s = sum + (a - sea);
                j += 1;
                p = p.wrapping_add(i64::from(step));
                at = at.wrapping_add(step);
                if j >= 4 {
                    if s > t.min_shore_cliff_candidate_ht_sum {
                        run.push(info);
                        pushed = true;
                    }
                    break;
                }
                sum = s;
            }
            if !pushed {
                if run.len() as u64 > i64::from(t.min_shore_cliff_size).cast_unsigned() {
                    self.create_shore_cliff(&run);
                    made = true;
                }
                run.clear();
            }
        }
        if run.len() as u64 > i64::from(tunables().min_shore_cliff_size).cast_unsigned() {
            self.create_shore_cliff(&run);
            made = true;
        }
        made
    }

    /// Computes the four corners of a w x h rectangle rotated by `angle` around (x, z): (-w/2, -h/2), (-w/2, h/2), (w/2, h/2), (w/2, -h/2).
    pub fn compute_rect_around_pt(pts: &mut [GridPoint<f32>; 4], x: f32, z: f32, w: f32, h: f32, angle: f32) {
        let (s, c) = sincosf(angle);
        let left = w * -0.5;
        let top = h * -0.5;
        pts[1].x = left;
        let neg_top = -top;
        pts[1].y = neg_top;
        let right = -left;
        pts[2].x = right;
        pts[2].y = neg_top;
        pts[3].x = right;
        pts[3].y = top;
        let cos_x = c * left - s * top;
        let sin_y = left * s + top * c;
        pts[0].x = cos_x + x;
        pts[0].y = sin_y + z;
        for p in &mut pts[1..] {
            let (a, b) = (p.x, p.y);
            let rx = c * a - s * b;
            let rz = a * s + b * c;
            p.x = rx + x;
            p.y = rz + z;
        }
    }

    /// For rows zmin..=zmax of the polygon, gives the first and one past the last vertex column. Columns are clamped to the column limit. The row clamp is unsigned.
    pub fn compute_spans_for_rectangle(
        &self,
        pts: &[GridPoint<f32>; 4],
        smin: &mut [i32],
        smax: &mut [i32],
        zmin: &mut i32,
        zmax: &mut i32,
    ) {
        *zmin = i32::MAX;
        *zmax = i32::MIN;
        let mut row_min;
        let mut k = 0;
        loop {
            let row_f = f2i(pts[k].y * 0.0625);
            if *zmax < row_f {
                *zmax = row_f;
            }
            row_min = *zmin;
            if row_min > row_f {
                *zmin = row_f;
                row_min = row_f;
            }
            if k == 3 {
                break;
            }
            k += 1;
        }
        if row_min < 0 {
            *zmin = 0;
            row_min = 0;
        }
        let cz = self.cell_count_z.get();
        if (*zmax).cast_unsigned() > cz.cast_unsigned() {
            *zmax = cz;
            row_min = *zmin;
        }
        if row_min > *zmax {
            return;
        }
        loop {
            let row = i64::from(row_min).wrap::<usize>();
            smin[row] = i32::MAX;
            smax[row] = i32::MIN;
            let row_y = row_min.to_f32_lossy() * 16.0;
            for e in 1..=4usize {
                let ey = pts[e - 1].y;
                let nx = if e == 4 { 0 } else { e };
                let ny = pts[nx].y;
                if (row_y >= ey && ny > row_y) || (ey > row_y && row_y >= ny) {
                    let mut col_x = pts[e - 1].x;
                    let nx_x = pts[nx].x;
                    if col_x != nx_x {
                        col_x = f2i((nx_x - col_x) / (ny - ey) * (row_y - ey) + col_x).to_f32_lossy();
                    }
                    let col_i = f2i(col_x * 0.0625);
                    if smin[row] > col_i {
                        smin[row] = col_i;
                    }
                    if smax[row] < col_i {
                        smax[row] = col_i;
                    }
                }
            }
            if smin[row] < 0 {
                smin[row] = 0;
            }
            let end = smax[row].wrapping_add(1);
            let cx = self.cell_count_x.get();
            smax[row] = if end.cast_unsigned() > cx.cast_unsigned() { cx } else { end };
            let more = row_min < *zmax;
            row_min += 1;
            if !more {
                break;
            }
        }
    }

    fn grow_rect(rect: &mut GridRect<i32>, x: i32, z: i32) {
        if rect.x1 > x {
            rect.x1 = x;
        }
        if rect.x2 < x {
            rect.x2 = x;
        }
        if z < rect.y1 {
            rect.y1 = z;
        }
        if z > rect.y2 {
            rect.y2 = z;
        }
    }

    /// Walks the rotated texture over the vertex spans, storing each texel in the brush context and calling `f`. Grows `rect` over the vertices changed. It ends as {`INT_MAX`, `INT_MAX`, `INT_MIN`, `INT_MIN`} when no vertex changed.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_brush_at_location_tex(
        &self,
        tex: &BrushTexture,
        x: i32,
        z: i32,
        size: f32,
        angle: f32,
        f: BrushFn,
        ctx: &mut TBrushContext,
        rect: &mut GridRect<i32>,
    ) {
        let (w, h) = (tex.width, tex.height);
        let tex_w = w.to_f32_lossy();
        let tex_h = h.to_f32_lossy();
        let scale_h = size / tex_w;
        let (s, c) = sincosf(angle);
        let mut pts = [GridPoint { x: 0.0f32, y: 0.0f32 }; 4];
        Self::compute_rect_around_pt(
            &mut pts,
            x.to_f32_lossy() * 16.0,
            z.to_f32_lossy() * 16.0,
            size,
            scale_h * tex_h,
            angle,
        );
        // 260 rows up to the original's largest terrain; more for a wider one.
        let span_rows = (self.cell_count_z.get().max(0) as usize + 4).max(260);
        let (mut smin, mut smax) = (vec![0i32; span_rows], vec![0i32; span_rows]);
        let (mut z0, mut z1) = (0i32, 0i32);
        self.compute_spans_for_rectangle(&pts, &mut smin, &mut smax, &mut z0, &mut z1);
        *rect = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };
        if z0 > z1 {
            return;
        }
        let half_w = tex_w * 0.5;
        let half_h = tex_h * 0.5;
        let step = 16.0 / scale_h;
        let dstep_x = c * step;
        let dstep_y = s * step;
        let mut row = z0;
        loop {
            let mut col = smin[row.wrap::<usize>()];
            let last = smax[row.wrap::<usize>()];
            if col <= last {
                let dx = col.wrapping_sub(x).to_f32_lossy() * step;
                let dz = row.wrapping_sub(z).to_f32_lossy() * step;
                let cdz = c * dz;
                let sdx = s * dx;
                let mut tv = cdz - sdx + half_h;
                let sdz = dz * s;
                let mut tu = dx * c + sdz + half_w;
                let base = (self.vert_count_x.get().cast_signed()).wrapping_mul(row);
                loop {
                    let tz = f2l(tv).trunc::<u32>();
                    let tx = f2l(tu).trunc::<u32>();
                    if h > tz && w > tx {
                        let idx = base.wrapping_add(col);
                        ctx.vertex_value =
                            tex.pixels[i64::from(tz.wrapping_mul(w).wrapping_add(tx).cast_signed()).wrap::<usize>()];
                        if f(self, idx, ctx) {
                            Self::grow_rect(rect, col, row);
                        }
                    }
                    let more = col < last;
                    col += 1;
                    tu += dstep_x;
                    tv -= dstep_y;
                    if !more {
                        break;
                    }
                }
            }
            let more = row < z1;
            row += 1;
            if !more {
                break;
            }
        }
    }

    /// Runs `f` `count` times over the spans of a size x size square.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_brush_at_location(
        &self,
        x: i32,
        z: i32,
        size: f32,
        angle: f32,
        f: BrushFn,
        count: u32,
        ctx: &mut TBrushContext,
        rect: &mut GridRect<i32>,
    ) {
        let mut pts = [GridPoint { x: 0.0f32, y: 0.0f32 }; 4];
        Self::compute_rect_around_pt(&mut pts, x.to_f32_lossy() * 16.0, z.to_f32_lossy() * 16.0, size, size, angle);
        let span_rows = (self.cell_count_z.get().max(0) as usize + 4).max(260);
        let (mut smin, mut smax) = (vec![0i32; span_rows], vec![0i32; span_rows]);
        let (mut z0, mut z1) = (0i32, 0i32);
        self.compute_spans_for_rectangle(&pts, &mut smin, &mut smax, &mut z0, &mut z1);
        *rect = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };
        for _ in 0..count {
            if z0 > z1 {
                continue;
            }
            let mut row = z0;
            loop {
                let mut col = smin[row.wrap::<usize>()];
                let last = smax[row.wrap::<usize>()];
                if col <= last {
                    let base = (self.vert_count_x.get().cast_signed()).wrapping_mul(row);
                    loop {
                        if f(self, base.wrapping_add(col), ctx) {
                            Self::grow_rect(rect, col, row);
                        }
                        let more = col < last;
                        col += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = row < z1;
                row += 1;
                if !more {
                    break;
                }
            }
        }
    }

    /// Raises or lowers the vertex by |value - neutral| * strength.
    pub fn brush_fn_raise_lower(&self, i: i32, ctx: &TBrushContext) -> bool {
        let n = i32::from(ctx.desc.as_ref().expect("tBrushContext+0x20").neutral_value);
        let v = i32::from(ctx.vertex_value);
        if v == n {
            return false;
        }
        if v > n {
            self.raise_vertex(i.cast_unsigned(), (v - n).to_f32_lossy() * ctx.strength);
            return true;
        }
        self.lower_vertex(i.cast_unsigned(), (n - v).to_f32_lossy() * ctx.strength);
        true
    }

    /// Only acts when value >= 10 and a random draw out of 100 is at most 30. On land, picks a random point within the cell and makes one more random draw whose result is unused. Places flora at the vertex altitude and, in an established city, adds the aura.
    pub fn brush_fn_flora(&self, i: i32, ctx: &TBrushContext) -> bool {
        if ctx.vertex_value < 10 {
            return false;
        }
        if with_s_rand(|r| r.random_uint32_uniform(100)) > 30 {
            return false;
        }
        let depth = self.water().water.borrow()[i64::from(i).wrap::<usize>()].depth;
        if depth > 0.0 {
            // Posts event 0xaa62c9d5 to the simulation services with first argument 1 and the remaining arguments zero.
            if let Some(ss) = av_api::services::ctx().try_ss() {
                ss.post_event_data(1, 0xaa62_c9d5, 0, 0, 0);
            }
            return false;
        }
        let w = self.vert_count_x.get();
        let z = (i.cast_unsigned()) / w;
        let x = (i.cast_unsigned()) % w;
        if x >= self.cell_count_x.get().cast_unsigned() || z >= self.cell_count_z.get().cast_unsigned() {
            return false;
        }
        let fx = x.cast_signed().to_f32_lossy() * 16.0;
        let fz = z.cast_signed().to_f32_lossy() * 16.0;
        let x_max = fx + 16.0;
        let z_max = 16.0 + fz;
        let px = with_s_rand(|r| r.random_double_range_uniform(f64::from(fx), f64::from(x_max))).to_f32_lossy();
        let pz = with_s_rand(|r| r.random_double_range_uniform(f64::from(fz), f64::from(z_max))).to_f32_lossy();
        with_s_rand(|r| r.random_uint32_uniform(self.flora_type_count.get()));
        let py = self.get_altitude(px, pz);
        let mut p = [px, py, pz];
        let flora = self.flora_sim.borrow().clone().expect("cSTETerrain+0x148");
        flora.add_new_flora_occupant_at(0, &mut p, false);
        if !av_api::services::ctx().city().get_established() {
            return false;
        }
        av_api::services::ctx().aura_sim().add_transient_effect_kind(p[0], p[2], AuraSimulator_TransientAuraEffect(1));
        false
    }

    /// For each neighbour in the neighbour mask lower than the vertex by more than the cross threshold (even directions) or the diagonal threshold (odd directions), moves (diff - threshold) * value * strength / 256 from the vertex to that neighbour.
    pub fn brush_fn_smoothen(&self, i: i32, ctx: &TBrushContext) -> bool {
        if ctx.vertex_value == 0 {
            return false;
        }
        let base_val = f32::from(ctx.vertex_value) * ctx.strength;
        let w = self.vert_count_x.get();
        let z = ((i.cast_unsigned()) / w).cast_signed();
        let x = ((i.cast_unsigned()) % w).cast_signed();
        let mut mask: u8 = if x > 0 { 255 } else { 124 };
        if self.cell_count_x.get().cast_unsigned() <= x.cast_unsigned() {
            mask &= 0xc7;
        }
        if z <= 0 {
            mask &= 0xf1;
        }
        if self.cell_count_z.get().cast_unsigned() <= z.cast_unsigned() {
            mask &= 0x1f;
        }
        let scaled = base_val * 0.003_906_25;
        let t = tunables();
        let offs = self.neighbor_offsets.get();
        let mut changed = false;
        // `k` is also the direction bit and decides cross versus diagonal.
        #[allow(clippy::needless_range_loop, reason = "k is the direction bit and picks cross or diagonal")]
        for k in 0..8 {
            if mask & (1 << k) != 0 {
                let n = i64::from(offs[k]).wrapping_add(i64::from(i));
                let (a, b) = {
                    let v = self.vertices.borrow();
                    (v[i64::from(i).wrap::<usize>()].altitude, v[n.wrap::<usize>()].altitude)
                };
                let thr = if k & 1 == 0 { t.cross_ht_diff_threshold } else { t.diagonal_ht_diff_threshold };
                let d = a - b - thr;
                if d > 0.0 {
                    let m = d * scaled;
                    self.lower_vertex(i.cast_unsigned(), m);
                    self.raise_vertex(n.trunc::<u32>(), m);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Steps the value towards the target height by value * strength / 256. If the step reaches the target, sets the altitude directly.
    pub fn brush_fn_level(&self, i: i32, ctx: &TBrushContext) -> bool {
        if ctx.vertex_value == 0 {
            return false;
        }
        let step = f32::from(ctx.vertex_value) * ctx.strength * 0.003_906_25;
        let cur = self.vertices.borrow()[i64::from(i).wrap::<usize>()].altitude;
        let target = ctx.target_altitude;
        let diff = cur - target;
        if diff > 0.0 {
            if !(step >= diff) {
                self.lower_vertex(i.cast_unsigned(), step);
                return true;
            }
        } else if diff < 0.0 {
            if !(diff >= -step) {
                self.raise_vertex(i.cast_unsigned(), step);
                return true;
            }
        } else {
            return false;
        }
        self.set_altitude(i, target);
        true
    }

    /// Marks the vertex with `0x400` when the brush value is not zero.
    pub fn brush_fn_volcano_ash(&self, i: i32, ctx: &TBrushContext) -> bool {
        if ctx.vertex_value == 0 {
            return false;
        }
        self.vertices.borrow_mut()[i64::from(i).wrap::<usize>()].flags |= 0x400;
        true
    }

    /// Targets an altitude offset from the brush value relative to neutral, scaled by the level factor.
    /// Moves the vertex toward that target by |delta| / 16 per application, raising only dry vertices, and snaps it to the target with `SetAltitude` once the step reaches it.
    pub fn brush_fn_lake_bed(&self, i: i32, ctx: &TBrushContext) -> bool {
        let d = ctx.desc.as_ref().expect("tBrushContext+0x20");
        let rel = (i32::from(ctx.vertex_value) - i32::from(d.neutral_value)).to_f32_lossy();
        let offset = rel * d.lake_bed_values[i64::from(ctx.brush_level).wrap::<usize>()];
        if offset == 0.0 {
            return false;
        }
        let target = ctx.target_altitude + offset;
        let step = (offset * 0.0625).abs();
        let mut gap = target - self.vertices.borrow()[i64::from(i).wrap::<usize>()].altitude;
        if gap > 0.0 && self.water().water.borrow()[i64::from(i).wrap::<usize>()].depth <= 0.0 {
            if step > gap {
                self.set_altitude(i, target);
                return true;
            }
            self.raise_vertex(i.cast_unsigned(), step);
            return true;
        }
        if gap < 0.0 {
            gap = -gap;
            if !(step > gap) {
                self.lower_vertex(i.cast_unsigned(), step);
                return true;
            }
            self.set_altitude(i, target);
            return true;
        }
        false
    }

    /// Grows the rect by `pad`, clamped to 0 and to the grid bounds using a signed comparison.
    pub fn pad_rectangle(&self, r: &mut GridRect<i32>, pad: i32) {
        let y1 = r.y1.wrapping_sub(pad);
        r.y1 = y1;
        let x1 = r.x1.wrapping_sub(pad);
        r.x1 = x1;
        let x2 = r.x2.wrapping_add(pad);
        r.x2 = x2;
        let y2 = pad.wrapping_add(r.y2);
        r.y2 = y2;
        if y1 < 0 {
            r.y1 = 0;
        }
        if x1 < 0 {
            r.x1 = 0;
        }
        if x2 > self.cell_count_x.get() {
            r.x2 = self.cell_count_x.get();
        }
        if y2 > self.cell_count_z.get() {
            r.y2 = self.cell_count_z.get();
        }
    }

    /// Pads the rect by 1 for op 2; for op 7 adds a volcanic ash region.
    pub fn do_post_brush_application_operation(&self, op: i32, _ctx: &mut TBrushContext, r: &mut GridRect<i32>) {
        if op == 2 {
            self.pad_rectangle(r, 1);
            return;
        }
        if op != 7 {
            return;
        }
        self.add_volcanic_ash_region(r);
    }

    /// Returns false outside the vertex grid (checked with unsigned comparisons); otherwise returns whether every vertex in the rect is below sea level.
    pub fn are_sea_vertices(&self, r: &GridRect<i32>) -> bool {
        let w = self.vert_count_x.get();
        let h = self.vert_count_z.get();
        let x1 = r.x1;
        if w <= x1.cast_unsigned() {
            return false;
        }
        let mut y = r.y1;
        if h <= y.cast_unsigned() || w <= r.x2.cast_unsigned() || h <= r.y2.cast_unsigned() {
            return false;
        }
        if y > r.y2 {
            return true;
        }
        let mut row = (y.cast_unsigned()).wrapping_mul(w).wrapping_add(x1.cast_unsigned());
        let v = self.vertices.borrow();
        let sea = self.sea_level.get();
        loop {
            if x1 <= r.x2 {
                let mut p = i64::from(row.cast_signed()).wrap::<usize>();
                let mut c = x1 - 1;
                loop {
                    if !(sea > v[p].altitude) {
                        return false;
                    }
                    p += 1;
                    c += 1;
                    if c >= r.x2 {
                        break;
                    }
                }
            }
            row = row.wrapping_add(w);
            let more = y < r.y2;
            y += 1;
            if !more {
                return true;
            }
        }
    }

    pub fn is_sea_vertex(&self, i: i32) -> bool {
        self.sea_level.get() > self.vertices.borrow()[i64::from(i).wrap::<usize>()].altitude
    }

    /// True when the vertex's water depth is greater than zero.
    pub fn is_water_vertex(&self, i: i32) -> bool {
        self.water().water.borrow()[i64::from(i).wrap::<usize>()].depth > 0.0
    }

    /// Runs the weather simulator's moisture update over the cell rect, if a simulator is present. The weather
    /// takes the rect in world units, so each coordinate is scaled by a cell's width (16) in single precision and
    /// truncated back.
    pub fn update_moisture_values(&self, r: &GridRect<i32>) {
        let Some(w) = self.weather_sim.borrow().clone() else { return };
        let world = |v: i32| f2i(v.to_f32_lossy() * 16.0);
        let rect = GridRect { x1: world(r.x1), y1: world(r.y1), x2: world(r.x2), y2: world(r.y2) };
        w.update_moisture(&rect);
    }

    /// Zeroes the three surface land-type fields of every vertex in the rect.
    pub fn clear_surface_textures(&self, r: &GridRect<i32>) {
        self.for_rect(r, |v| {
            for k in 0..3 {
                v.land[k][0] = 0;
            }
        });
    }

    fn for_rect(&self, r: &GridRect<i32>, mut f: impl FnMut(&mut TVertex)) {
        let w = self.vert_count_x.get().cast_signed();
        let mut y = r.y1;
        if y > r.y2 {
            return;
        }
        loop {
            let mut x = r.x1;
            if x <= r.x2 {
                let mut idx = i64::from(w.wrapping_mul(y).wrapping_add(x)).wrap::<usize>();
                loop {
                    f(&mut self.vertices.borrow_mut()[idx]);
                    idx = idx.wrapping_add(1);
                    let more = x < r.x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = y < r.y2;
            y += 1;
            if !more {
                break;
            }
        }
    }

    /// Returns the x and z increment bits for each neighbour that lies inside the grid.
    pub fn get_neighbors(&self, x: i32, z: i32) -> i32 {
        let mut m: u8 = if x > 0 { 255 } else { 124 };
        if self.cell_count_x.get().cast_unsigned() <= x.cast_unsigned() {
            m &= 0xc7;
        }
        if z <= 0 {
            m &= 0xf1;
        }
        if self.cell_count_z.get().cast_unsigned() > z.cast_unsigned() {
            return i32::from(m);
        }
        m &= 0x1f;
        i32::from(m)
    }

    /// Returns the brush's radius from the brush description table, or the default radius for an unknown brush.
    pub fn brush_radius(&self, brush: u32) -> f32 {
        with_statics(|s| match s.brush_description_map.get(&brush) {
            Some(d) => d.radii[i64::from(self.brush_index.get()).wrap::<usize>()],
            None => BRUSH_RADIUS_DEFAULT,
        })
    }

    pub fn clear_vertex_property_flags(&self, r: &GridRect<i32>, mask: u16) {
        self.for_rect(r, |v| v.flags &= !mask);
    }

    /// Calls the internal-triangulation flip with `false` for the cell and clears flag `0x800`.
    pub fn clear_vertex_cliff_flip_triangulation_flags(&self, r: &GridRect<i32>) {
        let w = self.vert_count_x.get().cast_signed();
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        loop {
            let mut x = r.x1;
            if x <= r.x2 {
                loop {
                    let idx = i64::from(w.wrapping_mul(z).wrapping_add(x)).wrap::<usize>();
                    if self.vertices.borrow()[idx].flags & 0x800 != 0 {
                        self.flip_internal_triangulation(x.cast_unsigned(), z.cast_unsigned(), false);
                        self.vertices.borrow_mut()[idx].flags &= 0xf7ff;
                    }
                    let more = x < r.x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z += 1;
            if !more {
                break;
            }
        }
    }

    /// Posts a standard message carrying the given type and four data words to the message service, without deferring it.
    pub fn post_message_a(&self, ty: u32, d1: u64, d2: u64, d3: u64, d4: u64) {
        let Some(ms2) = ms2() else { return };
        let msg = StandardMessage::new();
        msg.set_type(ty);
        msg.set_data(1, d1);
        msg.set_data(2, d2);
        msg.set_data(3, d3);
        msg.set_data(4, d4);
        let msg: MessageRef = msg;
        ms2.message_post(&msg, false);
    }

    /// Posts the begin-long-operation message `0xea3b4cf1`.
    pub fn begin_long_terrain_operation(&self) {
        self.post_message_a((-365_229_327i32).cast_unsigned(), 0, 0, 0, 0);
    }

    /// Clears the decal map. If the brush is known and has a sound, plays that sound.
    /// Then begins a long terrain operation.
    pub fn begin_brush_scrub(&self, brush: u32, _b: u32) {
        self.decal_map.borrow_mut().clear();
        let found = with_statics(|s| s.brush_description_map.get(&brush).map(|d| (d.scrub_arg, d.scrub_sound)));
        if let Some((f0, sound)) = found {
            // Takes a reference to the sound service; if the brush has a sound, posts event `0xea451903` with that sound to it, then releases the reference.
            if let Some(ss) = ctx().try_ss()
                && sound != 0
            {
                ss.post_event_data(0xea45_1903, sound, f0, 0, 0);
            }
        }
        self.begin_long_terrain_operation();
    }
}

// ------------------------------------------------------------------------------------------------
// R-O0-19a, second pass: the texture lookup, the paint and effect brushes, the water proximity,
// the volcanic ash and the surface cover entries of the terrain ini.
// ------------------------------------------------------------------------------------------------

/// Identity rows copied into the placed effect's transform; the translation is then written over part of the last one.
const PLACE_EFFECT_ROW: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

/// Surface cover map: 0x800 bytes per terrain type, laid out as 32 rows of 16 u32 entries. The type and row are masked, then shifted to form the offset.
/// A row or type index past the end panics here instead of writing past the table.
pub const SURFACE_COVER_MAP_WORDS: usize = 0x800 / 4 * K_TERRAIN_TYPE_NAMES.len();

thread_local! {
    static SURFACE_COVER_MAP: RefCell<Vec<u32>> = RefCell::new(vec![0; SURFACE_COVER_MAP_WORDS]);
}

/// Access to [`SURFACE_COVER_MAP_WORDS`] u32 of sSurfaceCoverMap, flat: type * 0x200 + row * 16 + i.
pub fn with_surface_cover_map<R>(f: impl FnOnce(&mut [u32]) -> R) -> R {
    SURFACE_COVER_MAP.with(|m| f(&mut m.borrow_mut()))
}

/// Safe equivalent of libc `strtoul(s, NULL, base)` for `base` 10 or 16: skips leading whitespace, accepts an optional sign (a minus negates with wrap-around), skips a `0x` prefix in base 16, parses digits until the first invalid byte, and saturates at the C `unsigned long` maximum on overflow. Returns 0 when no digits are present.
fn strtoul_safe(b: &[u8], base: u32) -> u64 {
    let max = u64::from(std::ffi::c_ulong::MAX);
    let mut i = 0;
    while b.get(i).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')) {
        i += 1;
    }
    let mut neg = false;
    match b.get(i) {
        Some(b'-') => {
            neg = true;
            i += 1;
        }
        Some(b'+') => i += 1,
        _ => {}
    }
    if base == 16
        && b.get(i) == Some(&b'0')
        && b.get(i + 1).is_some_and(|c| c | 0x20 == b'x')
        && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        i += 2;
    }
    let mut acc: u64 = 0;
    let mut overflow = false;
    while let Some(d) = b.get(i).and_then(|&c| char::from(c).to_digit(base)) {
        match acc.checked_mul(u64::from(base)).and_then(|v| v.checked_add(u64::from(d))) {
            Some(v) if v <= max => acc = v,
            _ => overflow = true,
        }
        i += 1;
    }
    if overflow {
        return max;
    }
    if neg { acc.wrapping_neg() & max } else { acc }
}

/// Parses an unsigned integer: base 16 if it starts with 0x or 0X, or if a hex letter (a-f) appears before the first byte that is neither a digit nor a hex letter; otherwise base 10.
/// Parsed like libc `strtoul`.
fn convert_to_uint_ptr(s: &[u8]) -> u64 {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    let b = &s[..n];
    let mut base = 10;
    if b.first() == Some(&b'0') && b.get(1).map(|c| c | 0x20) == Some(b'x') {
        base = 16;
    } else {
        for &c in b {
            let v = c.wrapping_add(191);
            if v <= 37 && (270_582_939_711u64 >> (v & 63)) & 1 != 0 {
                base = 16;
                break;
            }
            if c.wrapping_sub(48) > 9 {
                break;
            }
        }
    }
    strtoul_safe(b, base)
}

/// Returns the text before the first delimiter and removes it from `s` along with the delimiter.
/// If there is no delimiter, returns an empty token and leaves `s` unchanged. An empty delimiter returns a copy of `s`.
fn split_token(s: &mut Vec<u8>, delim: &[u8]) -> Vec<u8> {
    if delim.is_empty() {
        return s.clone();
    }
    match s.windows(delim.len()).position(|w| w == delim) {
        Some(p) => {
            let tok = s[..p].to_vec();
            s.drain(..p + delim.len());
            tok
        }
        None => Vec::new(),
    }
}

impl Terrain {
    /// Maps vertex (x, z) into the brush texture ([`TBrushInfo::f8`]), rotated by the brush description's angle (one field if the component's flag byte is set, otherwise another) and scaled by the level's size times a parameter.
    /// The resulting texel is written to the context.
    pub fn get_texture_value(&self, x: i32, z: i32, ctx: &mut TBrushContext) -> bool {
        let desc = ctx.desc.clone().expect("tBrushContext+0x20");
        let tex = desc.texture.borrow().clone().expect("tBrushInfo+0x8 (the brush texture, slot +0x18)");
        let size = desc.texture_values[i64::from(ctx.brush_level).wrap::<usize>()] * ctx.params.scale_b;
        let angle = if desc.angle_index.trunc::<u8>() != 0 { ctx.desc_angles[1] } else { ctx.desc_angles[0] };
        let (w, h) = (tex.width, tex.height);
        let wf = u64::from(w).to_f32_lossy();
        let scale = size / wf;
        let half_w = wf * 0.5;
        let step = 16.0 / scale;
        let cx = f2i(ctx.center_x * 0.0625);
        let cz = f2i(0.0625 * ctx.center_y);
        let dx = x.wrapping_sub(cx).to_f32_lossy() * step;
        let dz = z.wrapping_sub(cz).to_f32_lossy() * step;
        let (s, c) = sincosf(angle);
        let tx = f2l(s * dz + c * dx + half_w).trunc::<u32>();
        if w <= tx {
            return false;
        }
        let tz = f2l(c * dz - s * dx + u64::from(h).to_f32_lossy() * 0.5).trunc::<u32>();
        if h <= tz {
            return false;
        }
        ctx.vertex_value = tex.pixels[i64::from(tz.wrapping_mul(w).wrapping_add(tx).cast_signed()).wrap::<usize>()];
        true
    }

    /// The entry for `key` in the decal map, inserted with a zero count when missing (the inlined
    /// map index operation of `BrushFnPaint` and `BrushFnPlaceEffect`: the new entry's key and
    /// count are written together, key and count 0). Unlike the original game, the entry's trailing
    /// field is not written (it holds heap garbage there); here it is set to 0.
    fn decal_count(&self, key: u32) -> u32 {
        self.decal_map.borrow_mut().entry(key).or_default().count
    }

    /// Requires the overlay manager, a component, a nonzero value under the vertex, and a vertex that lies on a cell.
    /// Counts the vertex's existing decals (at most the component's limit plus one), then adds a decal of the component's type (ids `0x7ab50e44`, `0x891b0e1a`) at a random point in the cell, with strength from the context.
    /// Random draws: angle in [0, range) when the range is positive, then x, then z. Always returns false.
    pub fn brush_fn_paint(&self, i: i32, ctx: &TBrushContext) -> bool {
        let Some(ov) = self.overlay_manager.borrow().clone() else { return false };
        let Some(desc) = ctx.desc.clone() else { return false };
        if ctx.vertex_value == 0 {
            return false;
        }
        let w = self.vert_count_x.get();
        let z = (i.cast_unsigned()) / w;
        let x = (i.cast_unsigned()) % w;
        if x >= self.cell_count_x.get().cast_unsigned() || z >= self.cell_count_z.get().cast_unsigned() {
            return false;
        }
        let key = w.wrapping_mul(z).wrapping_add(x);
        if self.decal_count(key) > desc.max_decals_per_vertex {
            return false;
        }
        self.decal_map.borrow_mut().get_mut(&key).expect("inserted above").count += 1;
        let res = PersistResourceKey {
            type_id: BRUSH_TEXTURE_TYPE,
            group_id: BRUSH_TEXTURE_GROUP,
            instance_id: desc.texture_instance_id,
        };
        let rot = if desc.rotation_range > 0.0 {
            with_s_rand(|r| r.random_double_range_uniform(0.0, f64::from(desc.rotation_range))).to_f32_lossy()
        } else {
            0.0
        };
        let (px, pz) = self.random_point_in_cell(x, z);
        let ov: Rc<dyn OverlayManagerInterface> = ov;
        ov.add_decal_key(&res, &Vector2 { x: px, y: pz }, ctx.strength, rot);
        false
    }

    /// The random point of cell (x, z) for the paint and place-effect brushes: sRand in [16x,
    /// min(world size in x, 16x + 16)) and then in [16z, min(world size in z, 16z + 16)). The world
    /// size is kept only when it is smaller (`minss`).
    fn random_point_in_cell(&self, x: u32, z: u32) -> (f32, f32) {
        let fx = x.cast_signed().to_f32_lossy() * 16.0;
        let fz = z.cast_signed().to_f32_lossy() * 16.0;
        let hx = fx + 16.0;
        let hz = 16.0 + fz;
        let mx = if self.world_size_x.get() < hx { self.world_size_x.get() } else { hx };
        let mz = if self.world_size_z.get() < hz { self.world_size_z.get() } else { hz };
        let px = with_s_rand(|r| r.random_double_range_uniform(f64::from(fx), f64::from(mx))).to_f32_lossy();
        let pz = with_s_rand(|r| r.random_double_range_uniform(f64::from(fz), f64::from(mz))).to_f32_lossy();
        (px, pz)
    }

    /// Applies to a component whose value at the vertex differs from its neutral value.
    /// Counts the vertex's effects (at most the component's limit plus one; no cell check here) and creates the visual effect from the component's effect ids on the effects manager.
    /// On success, counts it, places it at a random point in the cell at the greater of the terrain altitude and sea level, and starts it. Always returns false.
    pub fn brush_fn_place_effect(&self, i: i32, ctx: &TBrushContext) -> bool {
        let Some(desc) = ctx.desc.clone() else { return false };
        if ctx.vertex_value == desc.neutral_value {
            return false;
        }
        let w = self.vert_count_x.get();
        let z = (i.cast_unsigned()) / w;
        let x = (i.cast_unsigned()) % w;
        let key = w.wrapping_mul(z).wrapping_add(x);
        if self.decal_count(key) > desc.max_decals_per_vertex {
            return false;
        }
        let em = self.effects_manager.borrow().clone().expect("cSTETerrain+0x138 (effects manager)");
        let mut eff: Option<Rc<dyn VisualEffectInterface>> = None;
        if !em.create_visual_effect_by_ids(desc.effect_type_id, desc.effect_group_id, &mut eff) {
            return false;
        }
        self.decal_map.borrow_mut().get_mut(&key).expect("inserted above").count += 1;
        let r = PLACE_EFFECT_ROW;
        let mut t = Transform {
            generation: 0,
            flags: 0,
            rot: Matrix3 {
                rows: [
                    Vector3 { x: r[0], y: r[1], z: r[2] },
                    Vector3 { x: r[3], y: r[0], z: r[1] },
                    Vector3 { x: r[2], y: r[3], z: r[0] },
                ],
            },
            trans_scale: [r[1], r[2], r[3], 1.0],
        };
        let (px, pz) = self.random_point_in_cell(x, z);
        let alt = self.get_altitude(px, pz);
        let sea = self.sea_level.get();
        let y = if sea > alt { sea } else { alt };
        t.trans_scale[0] = px;
        t.trans_scale[1] = y;
        t.trans_scale[2] = pz;
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        let eff = eff.expect("CreateVisualEffect returned true");
        eff.set_source_transform(&t);
        eff.start(VisualEffectTransitionType(0));
        false
    }

    /// Grows the pending proximity rect by `r`. Once its area reaches 100 (computed in 32-bit), resets the rect to empty and zeroes two counters.
    /// Sets every vertex's distance to 0 for water vertices (counting them), or to `kMaxBeachWidth + 2` otherwise.
    /// If any water exists, floods the distances outward from the water up to `kMaxBeachWidth + 1`.
    pub fn compute_water_proximity_values(&self, r: &GridRect<i32>) {
        // Takes the minimum of the lower bounds and the maximum of the upper bounds in each field.
        let a = self.proximity_rect.get();
        let u = GridRect { x1: a.x1.min(r.x1), y1: a.y1.min(r.y1), x2: a.x2.max(r.x2), y2: a.y2.max(r.y2) };
        self.proximity_rect.set(u);
        if u.x2.wrapping_sub(u.x1).wrapping_mul(u.y2.wrapping_sub(u.y1)) < 100 {
            return;
        }
        self.ticks_since_proximity.set(0);
        self.proximity_rect.set(empty_rect());
        let mb = tunables().max_beach_width.trunc::<u8>();
        let land = mb.wrapping_add(2);
        self.number_of_water_vertices_f108.set(0);
        let rows = self.vert_count_z.get();
        let no_water = if rows == 0 {
            true
        } else {
            let sw = self.water();
            let water = sw.water.borrow();
            let mut grid = self.water_proximity.borrow_mut();
            for z in 0..rows {
                let cols = self.vert_count_x.get();
                let base = i64::from(cols.wrapping_mul(z).cast_signed());
                for x in 0..u64::from(cols) {
                    let wet = water[(base + x.cast_signed()).wrap::<usize>()].depth > 0.0;
                    let cell = &mut grid[z as usize][x.wrap::<usize>()];
                    if wet {
                        *cell = 0;
                        self.number_of_water_vertices_f108
                            .set(self.number_of_water_vertices_f108.get().wrapping_add(1));
                    } else {
                        *cell = land;
                    }
                }
            }
            self.number_of_water_vertices_f108.get() <= 0
        };
        let start = u8::from(no_water).wrapping_neg();
        if land <= start {
            return;
        }
        let count = mb.wrapping_sub(start).wrapping_add(1);
        ::av_lib::map_utilities::MapUtilities::flood_fill_distance(
            &mut self.water_proximity.borrow_mut(),
            start,
            count,
        );
    }

    /// Sprays volcanic ash land type over the rect, using the ash regions and the volcanic ash surface-cover entry (index 224).
    /// For each region in list order: grows `r` by the entry's spread and clamps it to the cells, then intersects it with the region; if the region equals the intersection, its field is reset to 0.
    /// Each ash vertex in that area sprays over its own square of the spread (clamped by unsigned comparison) intersected with `r`. The amount is the entry's falloff curve at 16 × distance, times (1 − age / life), times the entry's base strength, added as land type 224 where positive.
    pub fn spray_volcanic_ash(&self, r: &GridRect<i32>) {
        if self.volcanic_ash_regions.borrow().is_empty() {
            return;
        }
        let Some(info) = with_statics(|s| s.surface_cover_textures.get(&K_VOLCANIC_ASH_TEXTURE).cloned()) else {
            return;
        };
        let fdc = i64::from(self.brush_index.get()).wrap::<usize>();
        let (cx, cz) = (self.cell_count_x.get(), self.cell_count_z.get());
        let n = self.volcanic_ash_regions.borrow().len();
        for k in 0..n {
            let region = self.volcanic_ash_regions.borrow()[k];
            let rad = info.spread[fdc].cast_signed();
            let mut l = GridRect {
                x1: r.x1.wrapping_sub(rad),
                y1: r.y1.wrapping_sub(rad),
                x2: r.x2.wrapping_add(rad),
                y2: r.y2.wrapping_add(rad),
            };
            if l.y1 < 0 {
                l.y1 = 0;
            }
            if l.x1 < 0 {
                l.x1 = 0;
            }
            if l.x2 > cx {
                l.x2 = cx;
            }
            if l.y2 > cz {
                l.y2 = cz;
            }
            let a = l;
            if !l.intersect_rect(&a, &region.rect) {
                continue;
            }
            if l.x1 == region.rect.x1 && l.y1 == region.rect.y1 && l.x2 == region.rect.x2 && l.y2 == region.rect.y2 {
                self.volcanic_ash_regions.borrow_mut()[k].coverage = 0;
            }
            if l.y1 > l.y2 {
                continue;
            }
            let factor = (1.0
                - u64::from(region.age).to_f32_lossy() / u64::from(tunables().volcanic_ash_life_time).to_f32_lossy())
                * info.extent;
            let w = self.vert_count_x.get().cast_signed();
            let mut z = l.y1;
            loop {
                let mut x = l.x1;
                if x <= l.x2 {
                    loop {
                        let idx = i64::from(w.wrapping_mul(z).wrapping_add(x)).wrap::<usize>();
                        if self.vertices.borrow()[idx].flags & 0x400 != 0 {
                            self.spray_from_vertex(x, z, r, &info, fdc, factor);
                        }
                        let more = x < l.x2;
                        x = x.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                if z >= l.y2 {
                    break;
                }
                z += 1;
            }
        }
    }

    /// Inner loop of the ash spray, applied from one ash vertex.
    fn spray_from_vertex(&self, x: i32, z: i32, r: &GridRect<i32>, info: &TSurfaceCoverInfo, fdc: usize, factor: f32) {
        let rad = info.spread[fdc].cast_signed();
        let (cx, cz) = (self.cell_count_x.get(), self.cell_count_z.get());
        let x1 = x.wrapping_sub(rad);
        let x2 = rad.wrapping_add(x);
        let z1 = z.wrapping_sub(rad);
        let z2 = rad.wrapping_add(z);
        let mut m = GridRect {
            x1: if x1 < 0 { 0 } else { x1 },
            y1: if z1 < 0 { 0 } else { z1 },
            x2: if x2.cast_unsigned() > cx.cast_unsigned() { cx } else { x2 },
            y2: if z2.cast_unsigned() > cz.cast_unsigned() { cz } else { z2 },
        };
        let a = m;
        if !m.intersect_rect(&a, r) || m.y1 > m.y2 {
            return;
        }
        let w = self.vert_count_x.get().cast_signed();
        let curve = &info.curves[fdc];
        let mut zz = m.y1;
        loop {
            if m.x1 <= m.x2 {
                let row = w.wrapping_mul(zz);
                let dz = zz.wrapping_sub(z);
                let dz2 = dz.wrapping_mul(dz).to_f32_lossy();
                let mut xx = m.x1;
                loop {
                    let dx = xx.wrapping_sub(x).to_f32_lossy();
                    let d = (dx * dx + dz2).sqrt() * 16.0;
                    let v = response_curve_output(curve, d) * factor;
                    if v > 0.0 {
                        self.add_land_type_at_vertex(
                            row.wrapping_add(xx).cast_unsigned(),
                            K_VOLCANIC_ASH_TEXTURE.trunc::<u16>(),
                            v,
                        );
                    }
                    let more = xx < m.x2;
                    xx = xx.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = zz < m.y2;
            zz = zz.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Callback for the terrain ini's surface-cover section. The key, parsed as an integer, selects the row of terrain type `p3`, which receives 16 values.
    /// The value is split on commas; each piece is parsed as an integer and added to the terrain type's texture list.
    /// A last value with no trailing comma is never split off, so the final token is empty and parses as 0.
    pub fn add_temperature_and_moisture_to_surface_cover_entry(key: &str, value: &str, p3: u64) {
        let row = (convert_to_uint_ptr(key.as_bytes()) & 0xfff_ffff) as usize;
        let ty = (p3.trunc::<u32>() & 0x7f_ffff) as usize;
        let base = ty * 0x200 + row * 16;
        let mut rest = value.as_bytes().to_vec();
        for i in 0..16 {
            let tok = split_token(&mut rest, b",");
            let v = convert_to_uint_ptr(&tok).trunc::<u32>();
            with_surface_cover_map(|m| m[base + i] = v);
            Self::add_to_terrain_type_texture_list((p3.trunc::<u32>()).cast_signed(), v);
        }
    }
}

// Normals and cliffs, flat areas, wind erosion, and shore tracking.

/// `bool (Terrain::*)(int) const`: the vertex predicates of MarkRegion/ComputeBooleanFnForRect.
pub type VertexPredicate = fn(&Terrain, i32) -> bool;

/// The constant 1.0.
const K_ONE: f32 = 1.0;

/// X offsets for the four step directions of a level-area walk.
pub const K_LEVEL_OFFSET_X: [i32; 4] = [-1, 0, 1, 0];
pub const K_LEVEL_OFFSET_Z: [i32; 4] = [0, -1, 0, 1];

thread_local! {
    /// Texture grid cell count along X, one entry per level; starts zeroed.
    static TEXTURE_GRID_CELL_COUNT_X: Cell<[i32; 5]> = const { Cell::new([0; 5]) };
}

pub fn texture_grid_cell_count_x() -> [i32; 5] {
    TEXTURE_GRID_CELL_COUNT_X.with(std::cell::Cell::get)
}

/// Looks up the av_image factory class object through the COM object lookup, then creates from a grayscale image.
/// The lookup adds a reference that the caller's release balances.
/// Returns None when the framework or the class is unavailable.
fn gimex_factory() -> Option<Rc<dyn GimexFactoryInterface>> {
    ctx().create::<dyn GimexFactoryInterface>(CLSID_GZ_GIMEX_FACTORY)
}

/// Rounds x to an integer via the magic-number trick: adds -0.5 and 12582912.0, reads the integer from the mantissa bits, then adds one if that integer as a float equals x.
fn gray_image_floor(x: f32) -> i32 {
    let b = ((x + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let lo = b.wrapping_sub(0x4b40_0000);
    let hi = b.wrapping_add(0xb4c0_0001u32.cast_signed());
    if hi.to_f32_lossy() == x { hi } else { lo }
}

impl Terrain {
    /// Starts with all fields zeroed except the water surface display state, set to 1, and the proximity rect, set to the empty rect.
    /// The triangle grid iterator is not stored here, since nothing reads it yet.
    pub fn new() -> Self {
        let t = Self::default();
        t.water_surface_display_state.set(1);
        t.proximity_rect.set(GridRect {
            x1: K_EMPTY_RECT[0],
            y1: K_EMPTY_RECT[1],
            x2: K_EMPTY_RECT[2],
            y2: K_EMPTY_RECT[3],
        });
        t
    }

    /// The neighbour mask the original inlines (`IsShoreVertex`, `DoWindErosion`, `SmoothenMarkedRegion`,
    /// GetNeighborWithLowestWaterLevel): bit d = kXIncrement/kZIncrement direction d inside the grid.
    fn neighbor_mask(&self, x: i32, z: i32) -> u8 {
        let mut m: u8 = if x > 0 { 255 } else { 124 };
        if self.cell_count_x.get().cast_unsigned() <= x.cast_unsigned() {
            m &= 0xc7;
        }
        if z <= 0 {
            m &= 0xf1;
        }
        if self.cell_count_z.get().cast_unsigned() <= z.cast_unsigned() {
            m &= 0x1f;
        }
        m
    }

    fn neighbor(&self, i: i64, d: usize) -> usize {
        (i64::from(self.neighbor_offsets.get()[d]) + i).wrap::<usize>()
    }

    /// When both triangles are cliffs, tries the other diagonal.
    /// If one of that diagonal's triangles is not a cliff, flips the cell's internal triangulation, sets flag `0x800`, and marks with `8` only the vertices of the cliff triangles.
    /// Otherwise marks with `8` the vertices of the cliff triangles.
    pub fn mark_cliff(&self, i: i32, tri1: bool, tri2: bool) {
        let w = self.vert_count_x.get();
        let iu = i.wrap::<usize>();
        let below = w.wrapping_add(i.cast_unsigned()) as usize;
        let v_next = i + 1;
        if tri1 && tri2 {
            let (h0, h1, h2) = {
                let v = self.vertices.borrow();
                let h6 = v[below].altitude;
                (
                    v[iu].altitude - h6,
                    v[v_next.wrap::<usize>()].altitude - h6,
                    v[w.wrapping_add(i.cast_unsigned()).wrapping_add(1) as usize].altitude - h6,
                )
            };
            let ax = h0 * 16.0;
            let ay = h1 * 0.0;
            let bx = h1 * 16.0;
            let dx = ax - bx;
            let dy = ax - ay;
            let dy2 = dy * dy;
            let ny1 = (K_ONE / (dx * dx + 65536.0 + dy2).sqrt() * 256.0).abs();
            let max_y = tunables().max_normal_y_for_cliff;
            let nx_a = -16.0 * h2;
            let nx_b = h2 * 16.0;
            let ex = nx_a - ay;
            let ey = bx - nx_b;
            let ex2 = ex * ex;
            let ey2 = ey * ey;
            let ny2 = (K_ONE / (ex2 + 65536.0 + ey2).sqrt() * 256.0).abs();
            if !(max_y > ny1 && max_y > ny2) {
                self.flip_internal_triangulation((i.cast_unsigned()) % w, (i.cast_unsigned()) / w, true);
                let mut v = self.vertices.borrow_mut();
                v[iu].flags |= 0x800;
                if max_y > ny1 {
                    v[iu].flags |= 8;
                    v[below].flags |= 8;
                    v[v_next.wrap::<usize>()].flags |= 8;
                }
                if max_y > ny2 {
                    v[v_next.wrap::<usize>()].flags |= 8;
                    v[(i.cast_unsigned()).wrapping_add(w) as usize].flags |= 8;
                    v[(v_next.cast_unsigned()).wrapping_add(w) as usize].flags |= 8;
                }
                return;
            }
        }
        let mut v = self.vertices.borrow_mut();
        if tri1 {
            v[iu].flags |= 8;
            v[below].flags |= 8;
            v[(i.cast_unsigned()).wrapping_add(w).wrapping_add(1) as usize].flags |= 8;
        }
        if !tri2 {
            return;
        }
        v[iu].flags |= 8;
        v[(i.cast_unsigned()).wrapping_add(1).wrapping_add(w) as usize].flags |= 8;
        v[v_next.wrap::<usize>()].flags |= 8;
    }

    /// Computes face normals for the rect grown by one cell toward the top and left (clamped to the grid bounds), storing them in row buffers.
    /// Marks cliff cells, then computes each vertex normal as the normalized sum of the six touching faces, storing it in the vertex's normal fields.
    /// On a render-only terrain with a seam apron, the edge vertices also count the neighbouring cities' faces
    /// ([`Self::calculate_normals_and_assign_cliff_textures_with_apron`]).
    pub fn calculate_normals_and_assign_cliff_textures(&self, r: &GridRect<i32>) {
        // Only a render-only terrain stores its apron normals: the open city's are read by the simulation, so its
        // apron reaches its lighting only.
        let apron = if self.render_only.get() { self.seam_apron.borrow().clone() } else { None };
        self.calculate_normals_and_assign_cliff_textures_with_apron(r, apron.as_ref());
    }

    /// The normal pass itself, without any apron.
    fn calculate_normals_and_assign_cliff_textures_core(&self, r: &GridRect<i32>) {
        let mut b170 = self.normals_a.borrow_mut();
        let mut b188 = self.normals_b.borrow_mut();
        let mut cur_188 = true; // v4 = +0x188 (this row), v3 = +0x170 (previous row)
        let mut l = *r;
        self.clear_vertex_property_flags(r, 8);
        let x1 = if l.x1 <= 0 { 0 } else { l.x1 - 1 };
        l.x1 = x1;
        let mut z = if l.y1 <= 0 { 0 } else { l.y1 - 1 };
        l.y1 = z;
        if l.x2.cast_unsigned() > self.last_cell_x.get() {
            l.x2 = self.last_cell_x.get().cast_signed();
        }
        if l.y2.cast_unsigned() > self.last_cell_z.get() {
            l.y2 = self.last_cell_z.get().cast_signed();
        }
        self.clear_vertex_cliff_flip_triangulation_flags(&l);
        if z > l.y2 {
            return;
        }
        let ymax = tunables().max_normal_y_for_cliff;
        let mut x8 = x1;
        loop {
            if x8 <= l.x2 {
                let row = self.vert_count_x.get().wrapping_mul(z.cast_unsigned());
                loop {
                    let (h24, h25, h26, h27) = {
                        let v = self.vertices.borrow();
                        let w = self.vert_count_x.get();
                        let base = i64::from(x8.wrapping_add(row.cast_signed())).wrap::<usize>();
                        (
                            v[w.wrapping_add(row).wrapping_add(x8.cast_unsigned()) as usize].altitude,
                            v[(x8.cast_unsigned()).wrapping_add(w.wrapping_add(row)).wrapping_add(1) as usize].altitude,
                            v[base].altitude,
                            v[base + 1].altitude,
                        )
                    };
                    let dh_a = h24 - h26;
                    let dh_b = h25 - h26;
                    let dh_c = h27 - h26;
                    let dh_b_scaled = dh_b * 16.0;
                    let dh_a_scaled = dh_a * 16.0;
                    let zero_scaled = dh_b * 0.0;
                    let dh_c_scaled = dh_c * 16.0;
                    let edge_x = zero_scaled - dh_c_scaled;
                    let edge_z = dh_c_scaled - dh_b_scaled;
                    let face_x = dh_a_scaled - dh_b_scaled;
                    let face_z = zero_scaled - dh_a_scaled;
                    let n = if cur_188 { &mut b188 } else { &mut b170 };
                    let k = 2 * x8.wrap::<usize>();
                    let inv_len_a = K_ONE / (face_x * face_x + 65536.0 + face_z * face_z).sqrt();
                    let normal_y_a = inv_len_a * 256.0;
                    n[k] = Vector3 { x: face_x * inv_len_a, y: normal_y_a, z: face_z * inv_len_a };
                    let inv_len_b = K_ONE / (edge_x * edge_x + 65536.0 + edge_z * edge_z).sqrt();
                    let normal_y_b = inv_len_b * 256.0;
                    n[k + 1] = Vector3 { x: edge_x * inv_len_b, y: normal_y_b, z: edge_z * inv_len_b };
                    let tri1 = ymax > normal_y_a.abs();
                    let tri2 = ymax > normal_y_b.abs();
                    if tri1 || tri2 {
                        self.mark_cliff(row.wrapping_add(x8.cast_unsigned()).cast_signed(), tri1, tri2);
                    }
                    if x8 >= l.x2 {
                        break;
                    }
                    x8 += 1;
                }
            }
            if z >= r.y1 {
                let mut x = r.x1;
                if x <= r.x2 {
                    let (p, c) = if cur_188 { (&b170, &b188) } else { (&b188, &b170) };
                    let mut idx = i64::from(
                        (self.vert_count_x.get().wrapping_mul(z.cast_unsigned()).cast_signed()).wrapping_add(x),
                    );
                    loop {
                        let k = 2 * i64::from(x);
                        let cz = self.cell_count_z.get().cast_unsigned();
                        let (mut nx, mut ny, mut nz);
                        if x > 0 {
                            if (z.cast_unsigned()) < cz {
                                let q = c[(k - 1).wrap::<usize>()];
                                nx = q.x + 0.0;
                                ny = q.y + 0.0;
                                nz = q.z + 0.0;
                            } else {
                                (nx, ny, nz) = (0.0, 0.0, 0.0);
                            }
                            if z != 0 {
                                let (a, b) = (p[(k - 1).wrap::<usize>()], p[(k - 2).wrap::<usize>()]);
                                nx = nx + a.x + b.x;
                                ny = ny + a.y + b.y;
                                nz = nz + a.z + b.z;
                            }
                        } else {
                            (nx, ny, nz) = (0.0, 0.0, 0.0);
                        }
                        if self.cell_count_x.get().cast_unsigned() > x.cast_unsigned() {
                            if (z.cast_unsigned()) < cz {
                                let (a, b) = (c[k.wrap::<usize>()], c[(k + 1).wrap::<usize>()]);
                                nx = nx + a.x + b.x;
                                ny = ny + a.y + b.y;
                                nz = nz + a.z + b.z;
                            }
                            if z != 0 {
                                let a = p[k.wrap::<usize>()];
                                nx += a.x;
                                ny += a.y;
                                nz += a.z;
                            }
                        }
                        let len = (nx * nx + ny * ny + nz * nz).sqrt();
                        if len == 0.0 {
                            (nx, ny, nz) = (1.0, 1.0, 1.0);
                        }
                        let cliff_flag = K_ONE / (nz * nz + (nx * nx + ny * ny)).sqrt();
                        let mut v = self.vertices.borrow_mut();
                        v[idx.wrap::<usize>()].normal_and_color[0] = (nx * cliff_flag).to_bits();
                        v[idx.wrap::<usize>()].normal_and_color[1] = (ny * cliff_flag).to_bits();
                        v[idx.wrap::<usize>()].normal_and_color[2] = (cliff_flag * nz).to_bits();
                        drop(v);
                        idx += 1;
                        let more = x < r.x2;
                        x += 1;
                        if !more {
                            break;
                        }
                    }
                }
            }
            if z >= l.y2 {
                return;
            }
            z += 1;
            x8 = l.x1;
            cur_188 = !cur_188;
        }
    }

    /// True when any corner of the cell has water depth above zero.
    pub fn cell_has_water(&self, x: u32, z: u32) -> bool {
        self.cell_corners_any(x, z, |d| d > 0.0)
    }

    /// Whether the cell has land: true when a corner of the cell has water depth <= 0.
    pub fn cell_has_land(&self, x: u32, z: u32) -> bool {
        self.cell_corners_any(x, z, |d| d <= 0.0)
    }

    fn cell_corners_any(&self, x: u32, z: u32, f: impl Fn(f32) -> bool) -> bool {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return false;
        }
        let w = self.vert_count_x.get();
        let i = i64::from(z.wrapping_mul(w).wrapping_add(x).cast_signed());
        let sw = self.water();
        let water = sw.water.borrow();
        let below = (i.trunc::<u32>()).wrapping_add(w) as usize;
        f(water[i.wrap::<usize>()].depth)
            || f(water[i.wrap::<usize>() + 1].depth)
            || f(water[below].depth)
            || f(water[below + 1].depth)
    }

    /// Sets the sea level to the current level plus or minus `kSeaRaiseLowerAmount`.
    pub fn change_sea_level(&self, raise: bool) -> bool {
        let a = tunables().sea_raise_lower_amount;
        self.set_sea_level(self.sea_level.get() + if raise { a } else { -a })
    }

    /// Raises or lowers every vertex, then redisplays the terrain (both flags set, argument 1).
    pub fn change_terrain_level(&self, raise: bool, amount: f32) -> bool {
        let mut z = 0u32;
        while z < self.vert_count_z.get() {
            let w = self.vert_count_x.get().cast_signed();
            let start = w.wrapping_mul(z.cast_signed());
            if start < start.wrapping_add(w) {
                for k in 0..w {
                    let i = start.wrapping_add(k).cast_unsigned();
                    if raise { self.raise_vertex(i, amount) } else { self.lower_vertex(i, amount) }
                }
            }
            z += 1;
        }
        self.redisplay_terrain_rect(true, true, &self.terrain_rect.get(), 1)
    }

    /// Clears the `mask` property flags on every vertex.
    pub fn clear_vertex_property_flags_all(&self, mask: u16) {
        let n = self.vertex_count.get() as usize;
        let mut v = self.vertices.borrow_mut();
        for k in 0..n {
            v[k].flags &= !mask;
        }
    }

    /// Applies `f` to the vertices of the rectangle's spans; true when the hits reach `(int)(count * fraction)`.
    pub fn compute_boolean_fn_for_rect(&self, pts: &[GridPoint<f32>; 4], f: VertexPredicate, fraction: f32) -> bool {
        let span_rows = (self.cell_count_z.get().max(0) as usize + 4).max(260);
        let (mut smin, mut smax) = (vec![0i32; span_rows], vec![0i32; span_rows]);
        let (mut z0, mut z1) = (0i32, 0i32);
        self.compute_spans_for_rectangle(pts, &mut smin, &mut smax, &mut z0, &mut z1);
        let (mut hits, mut count) = (0i32, 0i32);
        if z0 <= z1 {
            let mut z = z0;
            loop {
                let (mut x, xe) = (smin[z.wrap::<usize>()], smax[z.wrap::<usize>()]);
                if x <= xe {
                    let base = (self.vert_count_x.get().cast_signed()).wrapping_mul(z);
                    loop {
                        count += 1;
                        hits += i32::from(f(self, base.wrapping_add(x)));
                        let more = x < xe;
                        x += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = z < z1;
                z += 1;
                if !more {
                    break;
                }
            }
        }
        hits >= f2i(count.to_f32_lossy() * fraction)
    }

    /// Computes the bounds of the vertices having any bit of `mask`; the bounds are {MAX, MAX, MIN, MIN} if none match.
    pub fn compute_bounds_of_marked_region(&self, r: &mut GridRect<i32>, mask: u16) {
        *r = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };
        let v = self.vertices.borrow();
        let mut z: i32 = 0;
        while (z.cast_unsigned()) < self.vert_count_z.get() {
            let w = self.vert_count_x.get();
            if w != 0 {
                let base = i64::from(w.wrapping_mul(z.cast_unsigned()).cast_signed());
                let mut x: u32 = 0;
                loop {
                    if v[(base + i64::from(x)).wrap::<usize>()].flags & mask != 0 {
                        let xi = x.cast_signed();
                        if xi < r.x1 {
                            r.x1 = xi;
                        }
                        if xi > r.x2 {
                            r.x2 = xi;
                        }
                        if z < r.y1 {
                            r.y1 = z;
                        }
                        if z > r.y2 {
                            r.y2 = z;
                        }
                    }
                    x += 1;
                    if x >= self.vert_count_x.get() {
                        break;
                    }
                }
            }
            z += 1;
        }
    }

    /// Min and max are set to `f32::MAX` and `-f32::MAX` when the rectangle is empty.
    pub fn find_min_and_max_heights_in_rect(&self, r: &GridRect<i32>, min: &mut f32, max: &mut f32) {
        *min = f32::MAX;
        *max = -f32::MAX;
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        let mut hi = -f32::MAX;
        let v = self.vertices.borrow();
        loop {
            let row = (self.vert_count_x.get().cast_signed()).wrapping_mul(z);
            let (s, e) = (r.x1.wrapping_add(row), row.wrapping_add(r.x2));
            if s <= e {
                let (mut idx, mut k) = (i64::from(s), i64::from(s) - 1);
                loop {
                    let mut h = v[idx.wrap::<usize>()].altitude;
                    if *min > h {
                        *min = h;
                        h = v[idx.wrap::<usize>()].altitude;
                        hi = *max;
                    }
                    if h > hi {
                        *max = h;
                        hi = h;
                    }
                    idx += 1;
                    k += 1;
                    if k >= i64::from(e) {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z += 1;
            if !more {
                break;
            }
        }
    }

    /// Uses the view-utilities service set up at startup; see [`Self::compute_min_and_max_altitude_for_terrain_redisplay_with`].
    pub fn compute_min_and_max_altitude_for_terrain_redisplay(&self, r: &GridRect<i32>, min: &mut f32, max: &mut f32) {
        let view_utilities = av_iface::services::ctx().view_utility_statics();
        self.compute_min_and_max_altitude_for_terrain_redisplay_with(r, min, max, Some(&*view_utilities));
    }

    /// Takes the view utilities as an argument; `None` means no view utilities are available.
    pub fn compute_min_and_max_altitude_for_terrain_redisplay_with(
        &self,
        r: &GridRect<i32>,
        min: &mut f32,
        max: &mut f32,
        vu: Option<&dyn av_iface::ViewUtilityStatics>,
    ) {
        let f58 = self.terrain_rect.get();
        if r.x1 == f58.x1 && r.y1 == f58.y1 && r.x2 == f58.x2 && r.y2 == f58.y2 {
            *min = self.min_height.get();
            *max = self.max_height.get();
        } else {
            self.find_min_and_max_heights_in_rect(r, min, max);
        }
        let at_edge = match vu {
            None => false,
            Some(vu) => {
                let mut edges = [0u8; 4];
                if r.y1 <= 0 {
                    edges[0] = 1;
                }
                if r.x2.cast_unsigned() >= self.cell_count_x.get().cast_unsigned() {
                    edges[1] = 1;
                }
                if r.y2.cast_unsigned() >= self.cell_count_z.get().cast_unsigned() {
                    edges[2] = 1;
                }
                if r.x1 <= 0 {
                    edges[3] = 1;
                }
                let (mut e1, mut e2) = (0i32, 0i32);
                vu.get_visible_edges(&mut e1, &mut e2);
                if edges[e1.wrap::<usize>()] == 0 && edges[e2.wrap::<usize>()] == 0 {
                    false
                } else {
                    *min = 0.0;
                    true
                }
            }
        };
        let (view_min, mut view_max) = match &*self.terrain_view.borrow() {
            None => (f32::MAX, -f32::MAX),
            Some(view) => {
                let view = view.borrow();
                (view.max_height, view.min_height)
            }
        };
        let (lo, hi) = (self.min_height.get(), self.max_height.get());
        let raised = if view_min > hi {
            *max = view_min;
            true
        } else {
            false
        };
        if !at_edge {
            if lo > view_max {
                *min = view_max;
            } else {
                let lowered = *min + -20.0;
                *min = lowered;
                view_max = if view_max < lo { view_max } else { lo };
                if view_max > lowered {
                    *min = view_max;
                }
            }
        }
        if !raised {
            let sea_min = *max + 20.0;
            *max = sea_min;
            let alt_min = if view_min > hi { view_min } else { hi };
            if sea_min > alt_min {
                *max = alt_min;
            }
        }
        if *min < 0.0 {
            *min = 0.0;
        }
        let top = tunables().max_terrain_height;
        if *max > top {
            *max = top;
        }
        let sea = self.sea_level.get();
        if sea > *max {
            *max = sea;
        }
    }

    /// Samples the image (at the floored, stepped coordinates) into the altitudes, scaled by `kImageImportScaleFactor`, then releases the buffer and sets the related state field.
    /// A width or height of 0 returns false without releasing the buffer.
    pub fn create_from_gray_scale_image_buffer(&self, buf: &dyn BufferInterface) -> bool {
        let width = buf.width();
        if width == 0 {
            return false;
        }
        let w = self.vert_count_x.get();
        let height = buf.height();
        if height == 0 {
            return false;
        }
        if self.vert_count_z.get() != 0 {
            let sx = width.to_f32_lossy() / w.to_f32_lossy();
            let sz = height.to_f32_lossy() / self.vert_count_z.get().to_f32_lossy();
            let (mut zf, mut row) = (0.0f32, 0u32);
            loop {
                let zi = gray_image_floor(zf);
                if self.vert_count_x.get() != 0 {
                    let (mut xf, mut col) = (0.0f32, 0u32);
                    loop {
                        let xi = gray_image_floor(xf);
                        let pix = buf.get_pixel(xi.cast_unsigned(), zi.cast_unsigned()).trunc::<u8>();
                        let alt = f32::from(pix) * tunables().image_import_scale_factor;
                        let idx = self.vert_count_x.get().wrapping_mul(row).wrapping_add(col) as usize;
                        self.vertices.borrow_mut()[idx].altitude = alt;
                        col += 1;
                        xf += sx;
                        if col >= self.vert_count_x.get() {
                            break;
                        }
                    }
                }
                row += 1;
                zf += sz;
                if row >= self.vert_count_z.get() {
                    break;
                }
            }
        }
        framework::refcount::release(buf); // Releases the image buffer.
        self.created_from_image.set(true);
        true
    }

    /// Creates the terrain from a grayscale image file, using the image factory from COM ([`gimex_factory`]).
    pub fn create_from_gray_scale_image(&self, path: &EngineString) -> bool {
        self.create_from_gray_scale_image_with(path, gimex_factory())
    }

    /// Loads the file into a buffer (format argument 2), releases the factory, then creates the terrain from that buffer.
    pub fn create_from_gray_scale_image_with(
        &self,
        path: &EngineString,
        factory: Option<Rc<dyn GimexFactoryInterface>>,
    ) -> bool {
        let f = factory.expect("GZCOM()->GetClassObject(cGZGimexFactory): the original calls through null");
        let mut buf: Option<Rc<dyn BufferInterface>> = None;
        let ok = f.load_from_file_2(path, &mut buf, 2);
        framework::refcount::release(&*f); // Releases the factory.
        if !ok {
            return false;
        }
        self.create_from_gray_scale_image_buffer(&*buf.expect("LoadFromFile true without a buffer"))
    }

    /// When `MinHeight` is below `kMinTerrainHeight`, raises every vertex to that minimum and sets `MinHeight` to it.
    pub fn ensure_min_allowed_height(&self) {
        let m = tunables().min_terrain_height;
        if m > self.min_height.get() {
            let n = self.vertex_count.get() as usize;
            if n != 0 {
                let mut v = self.vertices.borrow_mut();
                for k in 0..n {
                    let h = v[k].altitude;
                    v[k].altitude = if m > h { m } else { h };
                }
            }
            self.min_height.set(m);
        }
    }

    /// Recomputes the stored minimum and maximum heights over every vertex; does nothing without a vertex array.
    pub fn find_min_and_max_heights(&self) {
        let v = self.vertices.borrow();
        if v.is_empty() {
            return;
        }
        let h0 = v[0].altitude;
        self.min_height.set(h0);
        self.max_height.set(h0);
        let (mut lo, mut hi) = (h0, h0);
        for k in 1..self.vertex_count.get() as usize {
            let h = v[k].altitude;
            if lo > h {
                self.min_height.set(h);
                lo = h;
            } else if h > hi {
                self.max_height.set(h);
                hi = h;
            }
        }
    }

    /// Flood-fills over the four neighbours above sea level whose altitude is within `max_diff` of the start's, marking them with `mask`.
    /// If more than `kMinCellsInUsefulFlatArea` cells are found, sets each to the start's altitude and returns true; otherwise undoes the marks and returns false.
    pub fn level_area_starting_at(&self, i: i32, max_diff: f32, mask: u16) -> bool {
        let mut list: Vec<i32> = Vec::new();
        let h0 = self.vertices.borrow()[i.wrap::<usize>()].altitude;
        list.push(i);
        let (mut count, mut k) = (1i32, 0i32);
        loop {
            let c = list[k.wrap::<usize>()];
            k += 1;
            let w = self.vert_count_x.get();
            let (z, x) = ((c.cast_unsigned()) / w, (c.cast_unsigned()) % w);
            for d in 0..4 {
                let nx = K_LEVEL_OFFSET_X[d] + x.cast_signed();
                if nx >= 0 && (nx.cast_unsigned()) < self.vert_count_x.get() {
                    let nz = K_LEVEL_OFFSET_Z[d] + z.cast_signed();
                    if nz >= 0 && (nz.cast_unsigned()) < self.vert_count_z.get() {
                        let n = (nz.cast_unsigned())
                            .wrapping_mul(self.vert_count_x.get())
                            .wrapping_add(nx.cast_unsigned())
                            .cast_signed();
                        let mut v = self.vertices.borrow_mut();
                        if v[n.wrap::<usize>()].flags & mask == 0 {
                            let h = v[n.wrap::<usize>()].altitude;
                            if h > self.sea_level.get() && max_diff > (h - h0).abs() {
                                v[n.wrap::<usize>()].flags |= mask;
                                list.push(n);
                                count += 1;
                            }
                        }
                    }
                }
            }
            if k >= count {
                break;
            }
        }
        if count > tunables().min_cells_in_useful_flat_area {
            // The bound is the count found, not the length of `list`.
            #[allow(clippy::needless_range_loop, reason = "the bound is the count found, not the length of list")]
            for j in 0..count.wrap::<usize>() {
                self.set_altitude(list[j], h0);
            }
            true
        } else {
            let mut v = self.vertices.borrow_mut();
            for j in 0..count.wrap::<usize>() {
                v[list[j].wrap::<usize>()].flags &= !mask;
            }
            false
        }
    }

    /// Around each vertex where `center` holds, marks with `mask` the vertices within a square of `radius` where `target` holds.
    pub fn mark_region(&self, radius: i32, center: VertexPredicate, target: VertexPredicate, mask: u16) {
        let reach = radius.wrapping_neg();
        let (mut z, mut zz_start) = (0u32, reach);
        while z < self.vert_count_z.get() {
            let zz_base = if zz_start > 0 { zz_start } else { 0 };
            if self.vert_count_x.get() != 0 {
                let mut row_base = self.vert_count_x.get().wrapping_mul(z);
                let z_hi = (z.cast_signed()).wrapping_add(radius);
                let z_lo_raw = (z.cast_signed()).wrapping_sub(radius);
                let z_lo = if z_lo_raw < 0 { 0 } else { z_lo_raw };
                let (mut dx_cur, mut x) = (reach, 0u32);
                loop {
                    let dx_clamped = if dx_cur > 0 { dx_cur } else { 0 };
                    if center(self, row_base.cast_signed()) {
                        let x_hi = (x.cast_signed()).wrapping_add(radius);
                        let x_lo = (x.cast_signed()).wrapping_sub(radius);
                        let (cx, cz) = (self.cell_count_x.get(), self.cell_count_z.get());
                        let x_hi_clamped = if x_hi > cx { cx } else { x_hi };
                        let z_hi_clamped = if z_hi < cz { z_hi } else { cz };
                        if z_lo <= z_hi_clamped {
                            let mut zz = zz_base;
                            loop {
                                let row = self.vert_count_x.get().wrapping_mul(zz.cast_unsigned());
                                let mut idx = i64::from((dx_clamped.cast_unsigned()).wrapping_add(row).cast_signed());
                                let mut xx = if x_lo < 0 { 0 } else { x_lo };
                                while xx <= x_hi_clamped {
                                    if target(self, row.wrapping_add(xx.cast_unsigned()).cast_signed()) {
                                        self.vertices.borrow_mut()[idx.wrap::<usize>()].flags |= mask;
                                    }
                                    idx += 1;
                                    xx += 1;
                                }
                                let more = zz < z_hi_clamped;
                                zz += 1;
                                if !more {
                                    break;
                                }
                            }
                        }
                    }
                    x += 1;
                    row_base = row_base.wrapping_add(1);
                    dx_cur += 1;
                    if x >= self.vert_count_x.get() {
                        break;
                    }
                }
            }
            z += 1;
            zz_start += 1;
        }
    }

    pub fn is_vertex_with_mark1(&self, i: i32) -> bool {
        self.vertices.borrow()[i.wrap::<usize>()].flags & 1 != 0
    }

    pub fn is_land_and_not_mark1(&self, i: i32) -> bool {
        let v = self.vertices.borrow();
        v[i.wrap::<usize>()].flags & 1 == 0 && v[i.wrap::<usize>()].altitude > self.sea_level.get()
    }

    pub fn is_vertex_with_mark3(&self, i: i32) -> bool {
        self.vertices.borrow()[i.wrap::<usize>()].flags & 4 != 0
    }

    pub fn is_land_and_not_mark3(&self, i: i32) -> bool {
        let v = self.vertices.borrow();
        v[i.wrap::<usize>()].flags & 4 == 0 && v[i.wrap::<usize>()].altitude > self.sea_level.get()
    }

    /// Runs `passes` smoothing passes over the rectangle: for each vertex and neighbour where either has `mask`, a height difference beyond the cross or diagonal threshold moves both marked ends by `(diff - threshold) * kWindErosionFactor`.
    pub fn smoothen_marked_region(&self, r: &GridRect<i32>, passes: i32, mask: u16) {
        for _ in 0..passes.max(0) {
            let mut z = r.y1;
            if z > r.y2 {
                continue;
            }
            loop {
                let mut x = r.x1;
                if x <= r.x2 {
                    let mut idx = i64::from((self.vert_count_x.get().cast_signed()).wrapping_mul(z).wrapping_add(x));
                    loop {
                        let m = self.neighbor_mask(x, z);
                        let own = self.vertices.borrow()[idx.wrap::<usize>()].flags;
                        let tun = tunables();
                        let mut bit: u32 = 1;
                        for d in 0..8usize {
                            if bit & u32::from(m) != 0 {
                                let n = self.neighbor(idx, d);
                                let (nf, diff) = {
                                    let v = self.vertices.borrow();
                                    (v[n].flags, v[idx.wrap::<usize>()].altitude - v[n].altitude)
                                };
                                if (own | nf) & mask != 0 {
                                    let threshold = if d & 1 == 0 {
                                        tun.cross_ht_diff_threshold
                                    } else {
                                        tun.diagonal_ht_diff_threshold
                                    };
                                    if diff > threshold {
                                        let amount = (diff - threshold) * tun.wind_erosion_factor;
                                        if own & mask != 0 {
                                            self.lower_vertex(idx.trunc::<u32>(), amount);
                                        }
                                        if nf & mask != 0 {
                                            self.raise_vertex(n.trunc::<u32>(), amount);
                                        }
                                    } else if -threshold > diff {
                                        let amount_neg = (-diff - threshold) * tun.wind_erosion_factor;
                                        if own & mask != 0 {
                                            self.raise_vertex(idx.trunc::<u32>(), amount_neg);
                                        }
                                        if nf & mask != 0 {
                                            self.lower_vertex(n.trunc::<u32>(), amount_neg);
                                        }
                                    }
                                }
                            }
                            bit = (bit << 1) & 0x1fe;
                        }
                        idx += 1;
                        let more = x < r.x2;
                        x += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = z < r.y2;
                z += 1;
                if !more {
                    break;
                }
            }
        }
    }

    /// Levels flat areas starting from each unmarked vertex whose altitude lies between the terrace altitudes.
    /// Each levelled area has its edges smoothed (marking the region, computing its bounds, then smoothing), then marks 1 and 2 are cleared.
    /// If `redisplay` is set, the terrain is redisplayed (both flags set, argument 0).
    pub fn create_flat_areas(&self, redisplay: bool) {
        self.find_min_and_max_heights();
        if self.vert_count_z.get() == 0 {
            return;
        }
        let tun = tunables();
        let (sea, hi) = (self.sea_level.get(), self.max_height.get());
        let lo_alt = sea + hi * tun.min_terrace_altitude_factor;
        let up_alt = sea + hi * tun.max_terrace_altitude_factor;
        let max_change = tun.max_terrain_height * tun.max_ht_change_to_flatten_factor;
        let mut any = false;
        let mut z = 0u32;
        loop {
            let w = self.vert_count_x.get();
            if w != 0 {
                let row = w.wrapping_mul(z).cast_signed();
                let mut x = 0u32;
                loop {
                    let idx = (i64::from(row) + i64::from(x)).wrap::<usize>();
                    let (f, h) = {
                        let v = self.vertices.borrow();
                        (v[idx].flags, v[idx].altitude)
                    };
                    if f & 1 == 0
                        && h > lo_alt
                        && up_alt > h
                        && self.level_area_starting_at(row.wrapping_add(x.cast_signed()), max_change, 1)
                    {
                        any = true;
                    }
                    x += 1;
                    if x >= self.vert_count_x.get() {
                        break;
                    }
                }
            }
            z += 1;
            if z >= self.vert_count_z.get() {
                break;
            }
        }
        if !any {
            return;
        }
        self.mark_region(
            tun.auto_flat_area_edge_smoothening_radius,
            Self::is_vertex_with_mark1,
            Self::is_land_and_not_mark1,
            2,
        );
        let mut r = GridRect::default();
        self.compute_bounds_of_marked_region(&mut r, 2);
        self.smoothen_marked_region(&r, tun.num_smoothing_passes_after_auto_flattening, 2);
        {
            let n = self.vertex_count.get() as usize;
            let mut v = self.vertices.borrow_mut();
            for k in 0..n {
                v[k].flags &= 0xfffc;
            }
        }
        if redisplay {
            self.redisplay_terrain_rect(true, true, &self.terrain_rect.get(), 0);
        }
    }

    /// Runs `passes` erosion passes: each vertex higher than a neighbour by more than the cross or diagonal threshold gives `excess * kWindErosionFactor` to that neighbour.
    pub fn do_wind_erosion(&self, passes: i32) {
        let mut n = self.vertex_count.get();
        for _ in 0..passes.max(0) {
            if n == 0 {
                continue;
            }
            let mut i: u32 = 0;
            loop {
                let w = self.vert_count_x.get();
                let (z, x) = ((i / w).cast_signed(), (i % w).cast_signed());
                let m = self.neighbor_mask(x, z);
                let tun = tunables();
                let mut bit: u32 = 1;
                for d in 0..8usize {
                    if bit & u32::from(m) != 0 {
                        let nb = self.neighbor(i64::from(i.cast_signed()), d);
                        let thr = if d & 1 == 0 { tun.cross_ht_diff_threshold } else { tun.diagonal_ht_diff_threshold };
                        let excess = {
                            let v = self.vertices.borrow();
                            v[i as usize].altitude - v[nb].altitude - thr
                        };
                        if excess > 0.0 {
                            let erosion = excess * tun.wind_erosion_factor;
                            self.lower_vertex(i, erosion);
                            self.raise_vertex(nb.trunc::<u32>(), erosion);
                        }
                    }
                    bit = (bit << 1) & 0x1fe;
                }
                i += 1;
                n = self.vertex_count.get();
                if n <= i {
                    break;
                }
            }
        }
    }

    /// Computes the square of `radius` around (x, z), clamped to the cells.
    pub fn create_vert_rect_around_vertex(&self, r: &mut GridRect<i32>, x: i32, z: i32, radius: i32) {
        let x_hi_raw = radius.wrapping_add(x).cast_unsigned();
        let x_lo_raw = x.wrapping_sub(radius);
        r.x1 = if x_lo_raw < 0 { 0 } else { x_lo_raw };
        let cx = self.cell_count_x.get().cast_unsigned();
        r.x2 = (if x_hi_raw > cx { cx } else { x_hi_raw }).cast_signed();
        let z_lo_raw = z.wrapping_sub(radius);
        r.y1 = if z_lo_raw < 0 { 0 } else { z_lo_raw };
        let z_hi_raw = radius.wrapping_add(z).cast_unsigned();
        let cz = self.cell_count_z.get().cast_unsigned();
        r.y2 = (if z_hi_raw > cz { cz } else { z_hi_raw }).cast_signed();
    }

    /// True when the vertex is above sea level and has a cross neighbour (directions 0, 2, 4, 6) below it.
    pub fn is_shore_vertex(&self, i: i32) -> bool {
        let sea = self.sea_level.get();
        let v = self.vertices.borrow();
        if sea >= v[i.wrap::<usize>()].altitude {
            return false;
        }
        let w = self.vert_count_x.get();
        let m = self.neighbor_mask(((i.cast_unsigned()) % w).cast_signed(), ((i.cast_unsigned()) / w).cast_signed());
        let mut d = 0;
        while d <= 7 {
            if (m >> d) & 1 != 0 && sea > v[self.neighbor(i64::from(i), d)].altitude {
                return true;
            }
            d += 2;
        }
        false
    }

    /// Flags the shore vertices with bit 0x10, first clearing that flag over the whole vertex grid (`CellCountX` by `CellCountZ`).
    pub fn detect_shore_vertices(&self) {
        let r = GridRect { x1: 0, y1: 0, x2: self.cell_count_x.get(), y2: self.cell_count_z.get() };
        self.clear_vertex_property_flags(&r, 16);
        let mut k = 0u32;
        while k < self.vertex_count.get() {
            if self.is_shore_vertex(k.cast_signed()) {
                self.vertices.borrow_mut()[k as usize].flags |= 0x10;
            }
            k += 1;
        }
    }

    /// Starting from the first water neighbour (direction 0), turns around the vertex to the next unmarked shore vertex, marks it and appends it to the back of `dq`, then continues from there.
    /// Stops at land above sea level or when no direction is left.
    pub fn track_shore_with_land_to_the_right(&self, i: i32, dq: &mut VecDeque<i32>, mask: u16) {
        let w = self.vert_count_x.get();
        let (mut z, mut x) = ((i.cast_unsigned()) / w, (i.cast_unsigned()) % w);
        let mut start = None;
        for d in 0..8usize {
            let nx = (K_X_INCREMENT[d].cast_unsigned()).wrapping_add(x);
            if self.vert_count_x.get() > nx {
                let nz = (K_Z_INCREMENT[d].cast_unsigned()).wrapping_add(z);
                if self.vert_count_z.get() > nz {
                    let n = nz.wrapping_mul(self.vert_count_x.get()).wrapping_add(nx).cast_signed();
                    if self.sea_level.get() > self.vertices.borrow()[n.wrap::<usize>()].altitude {
                        start = Some(d.trunc::<u32>());
                        break;
                    }
                }
            }
        }
        let Some(mut first_dir) = start else { return };
        let mut next_dir = (first_dir + 1) & 7;
        'outer: loop {
            let mut prev_dir = first_dir;
            while next_dir != first_dir {
                let nx = (K_X_INCREMENT[next_dir as usize].cast_unsigned()).wrapping_add(x);
                if self.vert_count_x.get() > nx {
                    let nz = (K_Z_INCREMENT[next_dir as usize].cast_unsigned()).wrapping_add(z);
                    if self.vert_count_z.get() > nz {
                        let n = self.vert_count_x.get().wrapping_mul(nz).wrapping_add(nx).cast_signed();
                        let mut v = self.vertices.borrow_mut();
                        let f = v[n.wrap::<usize>()].flags;
                        if f & 0x10 != 0 && f & mask == 0 {
                            v[n.wrap::<usize>()].flags = f | mask;
                            drop(v);
                            dq.push_back(n);
                            first_dir = (prev_dir + 5) & 7;
                            next_dir = (prev_dir + 6) & 7;
                            x = nx;
                            z = nz;
                            continue 'outer;
                        }
                        if v[n.wrap::<usize>()].altitude > self.sea_level.get() {
                            return;
                        }
                    }
                }
                prev_dir = next_dir;
                next_dir = (next_dir + 1) & 7;
            }
            return;
        }
    }

    /// The mirror of the right-hand tracker: starts from the last water neighbour (direction 7), turns the other way, and adds vertices to the front of `dq`.
    pub fn track_shore_with_land_to_the_left(&self, i: i32, dq: &mut VecDeque<i32>, mask: u16) {
        let w = self.vert_count_x.get();
        let (mut z, mut x) = ((i.cast_unsigned()) / w, (i.cast_unsigned()) % w);
        let mut d9: i32 = 7;
        loop {
            if d9 == -1 {
                return;
            }
            let nx = (K_X_INCREMENT[d9.wrap::<usize>()].cast_unsigned()).wrapping_add(x);
            if w > nx {
                let nz = (K_Z_INCREMENT[d9.wrap::<usize>()].cast_unsigned()).wrapping_add(z);
                if self.vert_count_z.get() > nz {
                    let n = nz.wrapping_mul(w).wrapping_add(nx).cast_signed();
                    if self.sea_level.get() > self.vertices.borrow()[n.wrap::<usize>()].altitude {
                        break;
                    }
                }
            }
            d9 -= 1;
        }
        let mut d15 = if d9 > 0 { d9 - 1 } else { 7 };
        loop {
            let mut found = false;
            if d15 != d9 {
                loop {
                    let nx = (K_X_INCREMENT[d15.wrap::<usize>()].cast_unsigned()).wrapping_add(x);
                    let w = self.vert_count_x.get();
                    let mut stop = false;
                    if w > nx {
                        let nz = (K_Z_INCREMENT[d15.wrap::<usize>()].cast_unsigned()).wrapping_add(z);
                        if self.vert_count_z.get() > nz {
                            let n = w.wrapping_mul(nz).wrapping_add(nx).cast_signed();
                            let mut v = self.vertices.borrow_mut();
                            let f = v[n.wrap::<usize>()].flags;
                            if f & 0x10 != 0 && f & mask == 0 {
                                v[n.wrap::<usize>()].flags = f | mask;
                                drop(v);
                                dq.push_front(n);
                                x = nx;
                                z = nz;
                                found = true;
                                stop = true;
                            } else if v[n.wrap::<usize>()].altitude > self.sea_level.get() {
                                stop = true;
                            }
                        }
                    }
                    if stop {
                        break;
                    }
                    let next = if d15 > 0 { d15 - 1 } else { 7 };
                    if next == d9 {
                        d15 = d9;
                        break;
                    }
                    d15 = next;
                }
            }
            let t = d15 + 4;
            d9 = t & 7;
            d15 = if d9 == 0 { 7 } else { (t & 7) - 1 };
            if !found {
                return;
            }
        }
    }

    /// Clears `dq`, appends `i`, marks it, then tracks the shore to the right and left from it.
    pub fn get_shore_starting_at_vert(&self, i: i32, dq: &mut VecDeque<i32>, mask: u16) {
        dq.clear();
        dq.push_back(i);
        self.vertices.borrow_mut()[i.wrap::<usize>()].flags |= mask;
        self.track_shore_with_land_to_the_right(i, dq, mask);
        self.track_shore_with_land_to_the_left(i, dq, mask);
    }

    /// Detects the shore vertices, then analyses each shore not yet visited (flagged 0x10 but not 0x1) and creates cliffs from it.
    /// If a cliff was made, marks the region with mask 8 around it and smooths it over 20 passes; with `redisplay`, redisplays the terrain.
    /// Finally clears marks 1, 2 and 4 from every vertex.
    pub fn create_shore_cliffs(&self, redisplay: bool) -> bool {
        self.detect_shore_vertices();
        let mut result = false;
        if self.vert_count_z.get() != 0 {
            let mut any = false;
            let mut z = 0u32;
            loop {
                let w = self.vert_count_x.get();
                if w != 0 {
                    let row = w.wrapping_mul(z).cast_signed();
                    let mut x = 0u32;
                    loop {
                        let idx = (i64::from(row) + i64::from(x)).wrap::<usize>();
                        if self.vertices.borrow()[idx].flags & 0x11 == 16 {
                            let mut shore = VecDeque::new();
                            self.get_shore_starting_at_vert(row.wrapping_add(x.cast_signed()), &mut shore, 1);
                            if self.analyze_shore_and_create_cliffs(&shore) {
                                any = true;
                            }
                        }
                        x += 1;
                        if x >= self.vert_count_x.get() {
                            break;
                        }
                    }
                }
                z += 1;
                if z >= self.vert_count_z.get() {
                    break;
                }
            }
            if any {
                self.mark_region(8, Self::is_vertex_with_mark3, Self::is_land_and_not_mark3, 2);
                let mut r = GridRect::default();
                self.compute_bounds_of_marked_region(&mut r, 2);
                self.smoothen_marked_region(&r, 20, 2);
                if redisplay {
                    self.redisplay_terrain_rect(true, true, &self.terrain_rect.get(), 0);
                }
                result = true;
            }
        }
        let n = self.vertex_count.get() as usize;
        let mut v = self.vertices.borrow_mut();
        for k in 0..n {
            v[k].flags &= 0xfff8;
        }
        result
    }

    /// For each of the 5 texture grids, the cell count along X is `257 / size + 1`, and one uniform random value in the range 0 to 65535 is drawn per cell, row by row.
    /// This is the only use of randomness in this module.
    pub fn determine_texture_family_members_for_grid_cells() {
        with_s_rand(Self::determine_texture_family_members_for_grid_cells_with);
    }

    /// Body that draws from the given random generator `rand`.
    pub fn determine_texture_family_members_for_grid_cells_with(rand: &mut Random) {
        Self::determine_texture_family_members_for_grid_cells_sized(rand, 257);
    }

    /// The same for a terrain with `vertices` vertices along a side (257 for every city up to 256 cells, so the
    /// random draws, and with them the terrain textures, stay the original's; 513 for a giant city).
    pub fn determine_texture_family_members_for_grid_cells_sized(rand: &mut Random, vertices: u32) {
        with_statics(|s| {
            for k in 0..5 {
                let g = s.texture_randomization_grid_size[k];
                let cx = vertices / g + 1;
                TEXTURE_GRID_CELL_COUNT_X.with(|c| {
                    let mut a = c.get();
                    a[k] = cx.cast_signed();
                    c.set(a);
                });
                let rows = (vertices / g).cast_signed();
                let n = ((rows + 1).cast_unsigned()).wrapping_mul(cx);
                s.texture_family_member_for_grid[k].resize(n as usize, 0);
                let mut row: i32 = 0;
                loop {
                    let cxi = texture_grid_cell_count_x()[k];
                    if cxi > 0 {
                        let base = i64::from(cxi.wrapping_mul(row));
                        let mut c: i64 = 0;
                        loop {
                            let r = rand.random_sint32_range_uniform(0, 65535).trunc::<u16>();
                            s.texture_family_member_for_grid[k][(base + c).wrap::<usize>()] = r;
                            c += 1;
                            if c.trunc::<i32>() >= cxi {
                                break;
                            }
                        }
                    }
                    let more = row < rows;
                    row += 1;
                    if !more {
                        break;
                    }
                }
            }
        });
    }

    /// Grows the shared texture family grids to cover terrains of `vertices` vertices on a side (a giant city's)
    /// when they do not yet. Every cell the grids already hold keeps its family member at the same row and column,
    /// so a city of an original size built afterwards reads the original's texture variation; only the new cells
    /// draw from the shared generator, row by row, and the generator's state is put back afterwards, so the
    /// terrain brushes that draw from it later are not moved. Does nothing before the tuning sized the grids.
    pub fn ensure_texture_family_grids(vertices: u32) {
        let counts = texture_grid_cell_count_x();
        let Some(sizes) = with_statics(|s| {
            s.texture_randomization_grid_size.get(..5).filter(|g| !g.contains(&0)).map(<[u32]>::to_vec)
        }) else {
            return;
        };
        let covered = sizes.iter().enumerate().all(|(k, &g)| counts[k] >= (vertices / g + 1).cast_signed());
        if covered {
            return;
        }
        with_s_rand(|rand| {
            let (a, b, cached, value) = rand.raw_state();
            with_statics(|s| {
                for (k, &g) in sizes.iter().enumerate() {
                    let side = vertices / g + 1;
                    let old_side = counts[k].max(0).cast_unsigned();
                    if old_side >= side {
                        continue;
                    }
                    let old = std::mem::take(&mut s.texture_family_member_for_grid[k]);
                    let old_rows = old.len() / old_side.max(1) as usize;
                    let mut grown = Vec::with_capacity((side * side) as usize);
                    for r in 0..side as usize {
                        for c in 0..side as usize {
                            let kept = (r < old_rows && c < old_side as usize).then(|| old[r * old_side as usize + c]);
                            grown.push(
                                kept.unwrap_or_else(|| rand.random_sint32_range_uniform(0, 65535).trunc::<u16>()),
                            );
                        }
                    }
                    s.texture_family_member_for_grid[k] = grown;
                    TEXTURE_GRID_CELL_COUNT_X.with(|cell| {
                        let mut a = cell.get();
                        a[k] = side.cast_signed();
                        cell.set(a);
                    });
                }
            });
            rand.set_raw_state(a, b, cached, value);
        });
    }

    /// Posts a standard message of type `ty` to the target through the message service.
    pub fn post_message_to_target(&self, ty: u32, target: &framework::message2::TargetRef) {
        let Some(ms2) = ms2() else { return };
        let msg = StandardMessage::new();
        msg.set_type(ty);
        let msg: MessageRef = msg;
        ms2.general_message_post_to_target(&msg, target);
    }

    /// Restores the water depth of the rectangle's vertices from the temporary water-level array.
    pub fn restore_water_levels_from_temp_array(&self, r: &mut GridRect<i32>) {
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        let temp = self.water_levels_temp.borrow();
        let sw = self.water();
        let mut water = sw.water.borrow_mut();
        loop {
            if r.x1 <= r.x2 {
                let mut idx = i64::from(r.x1.wrapping_add((self.vert_count_x.get().cast_signed()).wrapping_mul(z)));
                let mut k = r.x1 - 1;
                loop {
                    water[idx.wrap::<usize>()].depth = temp[idx.wrap::<usize>()];
                    idx += 1;
                    k += 1;
                    if k >= r.x2 {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z += 1;
            if !more {
                break;
            }
        }
    }

    /// Returns the direction of the steepest drop in altitude plus water depth: cross neighbours are checked first, then diagonals, which must beat the best cross drop times `kRoot2`.
    /// Returns -1 if nothing drops.
    pub fn get_neighbor_with_lowest_water_level(&self, i: i32) -> i32 {
        /// The function's static kRoot2 (1.4142135f).
        const K_ROOT2: f32 = std::f32::consts::SQRT_2;
        let w = self.vert_count_x.get();
        let m = self.neighbor_mask(((i.cast_unsigned()) % w).cast_signed(), ((i.cast_unsigned()) / w).cast_signed());
        let v = self.vertices.borrow();
        let sw = self.water();
        let water = sw.water.borrow();
        let iu = i64::from(i);
        let level = |k: usize| v[k].altitude + water[k].depth;
        let here_level = level(iu.wrap::<usize>());
        let (mut best, mut dir) = (0.0f32, -1i32);
        let mut d = 0usize;
        while d <= 7 {
            if (m >> d) & 1 != 0 {
                let drop = here_level - level(self.neighbor(iu, d));
                if drop > best {
                    best = drop;
                    dir = d.trunc::<i32>();
                }
            }
            d += 2;
        }
        let mut diag_drop = best * K_ROOT2;
        let mut d = 1usize;
        loop {
            if (m >> d) & 1 != 0 {
                let drop = here_level - level(self.neighbor(iu, d));
                if drop > diag_drop {
                    diag_drop = drop;
                    dir = d.trunc::<i32>();
                }
            }
            if d >= 6 {
                break;
            }
            d += 2;
        }
        dir
    }
}

// Terrain type, sea level, texture update accumulation and wave producers.

/// 2*pi, pi and pi/2 as the float immediates of `TryToCreateWaveProducerForShore`.
const K_TWO_PI: f32 = 6.283_185_5;
const K_PI: f32 = 3.141_592_7;
const K_HALF_PI: f32 = 1.570_796_4;

/// `kMinSeaLevel` and `kMaxSeaLevel` default to -10.1 and 200.1.
/// The terrain exemplar overrides them with properties, so they live in [`TerrainReadStatics`].
pub const K_MIN_SEA_LEVEL_INIT: f32 = f32::from_bits(0xc121_999a);
/// See [`K_MIN_SEA_LEVEL_INIT`].
pub const K_MAX_SEA_LEVEL_INIT: f32 = f32::from_bits(0x4348_199a);

/// The minimum sea level; see [`K_MIN_SEA_LEVEL_INIT`].
pub fn k_min_sea_level() -> f32 {
    read_statics_19d().k_min_sea_level
}

/// The maximum allowed sea level (see [`K_MIN_SEA_LEVEL_INIT`]).
pub fn k_max_sea_level() -> f32 {
    read_statics_19d().k_max_sea_level
}

/// Fixed gap between consecutive waves: 64.0.
pub fn k_inter_wave_gap() -> f32 {
    f32::from_bits(0x4280_0000)
}

/// Largest orientation difference, in radians, that a shore may have from the mean wave orientation and still get a wave producer. Fixed at 0.17.
pub fn k_wave_max_orientation_difference() -> f32 {
    f32::from_bits(0x3e2e_147b)
}

/// The most producers a wave can hold. No wave object is ever created, so the wave pointer stays null and [`update_wave_producers`] returns at its first check.
/// Read from `SteWaterWave::max_producers`.
fn wave_max_producers(w: &crate::water_wave::SteWaterWave) -> i32 {
    w.max_producers.get()
}

/// Uses the `x86_64` libm `atan2f` from `framework::x86_libm`, bit for bit. It returns +-0x40490fda where a correctly rounded atan2f gives +-pi.
fn atan2f(y: f32, x: f32) -> f32 {
    framework::x86_libm::atan2f(y, x)
}

/// Uses the `x86_64` libm `cosf` and `sinf` from `framework::x86_libm`, bit for bit.
fn cosf(a: f32) -> f32 {
    framework::x86_libm::cosf(a)
}

fn sinf(a: f32) -> f32 {
    framework::x86_libm::sinf(a)
}

/// Calls made outside their own bodies by `SetTerrainType`, `SetSeaLevel`, `StopAccumulatingTextureUpdates`, `TryToCreateWaveProducerForShore` and `UpdateWaveProducers`. [`TerrainSelfCalls`] is the terrain itself; tests substitute doubles for these calls.
pub trait TerrainWaveCalls {
    /// Posts a message of type `ty` with four data words.
    fn post_message_a(&mut self, ty: u32, d1: u64, d2: u64, d3: u64, d4: u64);
    /// Assigns surface textures and colours for the rectangle `r`. May change `r`.
    fn assign_surface_textures_and_colors(&mut self, r: &mut GridRect<i32>);
    /// Redisplays the terrain, taking altitudes and water flags, an integer rectangle, and a flags
    /// value.
    fn redisplay_terrain(&mut self, altitudes: bool, water: bool, r: &GridRect<i32>, flags: u32);
    /// Resets the surface water, the terrain's surface-water member, to sea level over `r`.
    fn reset_water_to_sea_level(&mut self, r: &GridRect<i32>);
    /// Detects which vertices lie on the shore.
    fn detect_shore_vertices(&mut self);
    /// Walks the shore starting at vertex `i`, adding vertices to `dq` and selecting them by flag `mask`.
    fn get_shore_starting_at_vert(&mut self, i: i32, dq: &mut VecDeque<i32>, mask: u16);
    /// The water wave's producers: None when there is no wave, else the producer count and the
    /// most-producers count.
    fn wave_producer_counts(&mut self) -> Option<(i32, i32)>;
    /// The mean wave orientation, `None` when there are no wave producers.
    fn mean_wave_orientation(&mut self) -> Option<f32>;
    /// Adds a wave producer at (x, z) with the given angle and returns the result flag.
    fn add_producer(&mut self, x: f32, z: f32, angle: f32) -> bool;
    /// Checks whether a wave producer can be placed at the given x, z and angle.
    fn is_good_wave_producer_location(&mut self, x: f32, z: f32, angle: f32) -> bool;
}

/// [`TerrainWaveCalls`] on the terrain itself (what the original calls).
pub struct TerrainSelfCalls<'a>(pub &'a Terrain);

impl TerrainWaveCalls for TerrainSelfCalls<'_> {
    fn post_message_a(&mut self, ty: u32, d1: u64, d2: u64, d3: u64, d4: u64) {
        self.0.post_message_a(ty, d1, d2, d3, d4);
    }
    fn assign_surface_textures_and_colors(&mut self, r: &mut GridRect<i32>) {
        self.0.assign_surface_textures_and_colors(r);
    }
    fn redisplay_terrain(&mut self, altitudes: bool, water: bool, r: &GridRect<i32>, flags: u32) {
        let _ = self.0.redisplay_terrain_rect(altitudes, water, r, flags);
    }
    fn reset_water_to_sea_level(&mut self, r: &GridRect<i32>) {
        self.0.water().reset_water_to_sea_level(r);
    }
    fn detect_shore_vertices(&mut self) {
        self.0.detect_shore_vertices();
    }
    fn get_shore_starting_at_vert(&mut self, i: i32, dq: &mut VecDeque<i32>, mask: u16) {
        self.0.get_shore_starting_at_vert(i, dq, mask);
    }
    fn wave_producer_counts(&mut self) -> Option<(i32, i32)> {
        let wave = self.0.water_wave.borrow().clone()?;
        Some((wave.producer_count.get(), wave_max_producers(&wave)))
    }
    fn mean_wave_orientation(&mut self) -> Option<f32> {
        let wave = self.0.water_wave.borrow().clone().expect("cSTETerrain+0x128 (cSTEWaterWave)");
        wave.mean_wave_orientation()
    }
    fn add_producer(&mut self, x: f32, z: f32, angle: f32) -> bool {
        let wave = self.0.water_wave.borrow().clone().expect("cSTETerrain+0x128 (cSTEWaterWave)");
        wave.add_producer(x, z, angle)
    }
    fn is_good_wave_producer_location(&mut self, x: f32, z: f32, angle: f32) -> bool {
        self.0.is_good_wave_producer_location(x, z, angle)
    }
}

impl Terrain {
    /// Sets the terrain type. See [`Self::set_terrain_type_with`].
    pub fn set_terrain_type(&self, ty: i32) -> bool {
        self.set_terrain_type_with(ty, &mut TerrainSelfCalls(self))
    }

    /// Returns true without changing anything if the type is already set. Otherwise stores the type and posts message 0xc922eb91 with the type, sign-extended to 64 bits. Then it reassigns surface textures and colours and redisplays the terrain without the full-redisplay flags, over the whole grid {0, 0, `CellCountX`, `CellCountZ`}, as assign leaves it. Returns true.
    pub fn set_terrain_type_with(&self, ty: i32, c: &mut dyn TerrainWaveCalls) -> bool {
        if self.terrain_type.get() == ty {
            return true;
        }
        self.terrain_type.set(ty);
        c.post_message_a(0xc922_eb91, i64::from(ty).cast_unsigned(), 0, 0, 0);
        let mut r = GridRect { x1: 0, y1: 0, x2: self.cell_count_x.get(), y2: self.cell_count_z.get() };
        c.assign_surface_textures_and_colors(&mut r);
        c.redisplay_terrain(false, false, &r, 0);
        true
    }

    /// Sets the sea level. See [`Self::set_sea_level_with`].
    pub fn set_sea_level(&self, h: f32) -> bool {
        self.set_sea_level_with(h, &mut TerrainSelfCalls(self))
    }

    /// Returns false if the height is outside [kMinSeaLevel, kMaxSeaLevel] or is NaN. Otherwise stores the level, resets the surface water to sea level, posts message 0x89171496, redisplays the terrain over the water rectangle with both redisplay flags set, and returns true.
    pub fn set_sea_level_with(&self, h: f32, c: &mut dyn TerrainWaveCalls) -> bool {
        if h >= k_min_sea_level() && k_max_sea_level() >= h {
            self.sea_level.set(h);
            c.reset_water_to_sea_level(&self.terrain_rect.get());
            c.post_message_a(0x8917_1496, 0, 0, 0, 0);
            c.redisplay_terrain(true, true, &self.terrain_rect.get(), 0);
            return true;
        }
        false
    }

    /// Stops accumulating texture updates. See [`Self::stop_accumulating_texture_updates_with`].
    pub fn stop_accumulating_texture_updates(&self) {
        self.stop_accumulating_texture_updates_with(&mut TerrainSelfCalls(self));
    }

    /// Does nothing if not accumulating. Otherwise clears the flag. An empty rectangle (x1 > x2 or y1 > y2) is left as it is. Otherwise assigns textures and colours over the accumulated rectangle (passed by reference, so it may change), redisplays it, then resets the rectangle to the empty rectangle.
    pub fn stop_accumulating_texture_updates_with(&self, c: &mut dyn TerrainWaveCalls) {
        if !self.is_accumulating_texture_updates.get() {
            return;
        }
        self.is_accumulating_texture_updates.set(false);
        // Edits coalesced by a giant city's replay are notified here, once, over the union of their rectangles;
        // outside the replay nothing is coalesced and this is the original's stop.
        let altitudes_changed = self.accumulated_altitudes_changed.replace(false);
        let water_changed = self.accumulated_water_changed.replace(false);
        let flags = self.accumulated_edit_flags.replace(0);
        let mut r = self.accumulated_texture_rect.get();
        if r.x1 > r.x2 || r.y1 > r.y2 {
            return;
        }
        let edited = r;
        if altitudes_changed {
            self.find_min_and_max_heights();
        }
        c.assign_surface_textures_and_colors(&mut r);
        self.accumulated_texture_rect.set(r);
        let pack = |a: i32, b: i32| i64::from(a.wrapping_shl(16).wrapping_add(b)).cast_unsigned();
        let (xs, zs) = (pack(edited.x1, edited.x2), pack(edited.y1, edited.y2));
        if altitudes_changed {
            self.post_message_a(663_642_115, xs, zs, 0, u64::from(flags));
        }
        if water_changed {
            self.post_message_a(1_737_387_578, xs, zs, 0, u64::from(flags));
        }
        c.redisplay_terrain(false, false, &self.accumulated_texture_rect.get(), flags);
        self.accumulated_texture_rect.set(GridRect {
            x1: K_EMPTY_RECT[0],
            y1: K_EMPTY_RECT[1],
            x2: K_EMPTY_RECT[2],
            y2: K_EMPTY_RECT[3],
        });
    }

    /// The world position (x, z) of vertex `v`, as the shore wave producer code computes it: an
    /// unsigned divide by 0x50, times 16, then an unsigned integer to float conversion.
    fn wave_vertex_pos(&self, v: i32) -> (f32, f32) {
        let n = self.vert_count_x.get();
        let u = v.cast_unsigned();
        ((u % n).wrapping_shl(4).to_f32_lossy(), (u / n).wrapping_shl(4).to_f32_lossy())
    }

    /// Tries to create a wave producer for the shore. See [`Self::try_to_create_wave_producer_for_shore_with`].
    pub fn try_to_create_wave_producer_for_shore(
        &self,
        dq: &VecDeque<i32>,
        a: i32,
        b: i32,
        x: &mut f32,
        z: &mut f32,
        angle: &mut f32,
    ) -> bool {
        self.try_to_create_wave_producer_for_shore_with(dq, a, b, x, z, angle, &mut TerrainSelfCalls(self))
    }

    /// The orientation is atan2 from shore vertex `a` to vertex `b`, plus pi/2, folded into [0, 2pi). `angle` is always written.
    /// If there is a mean wave orientation, returns false when both the angular distance to it (folded at pi) and 2pi minus that distance exceed kWaveMaxOrientationDifference.
    /// Otherwise the position is the midpoint of `a` and `b`, moved back kDistFromShoreToWaveStartLocation along the orientation. The result is IsGoodWaveProducerLocation(x, z, angle).
    #[allow(clippy::too_many_arguments)]
    pub fn try_to_create_wave_producer_for_shore_with(
        &self,
        dq: &VecDeque<i32>,
        a: i32,
        b: i32,
        x: &mut f32,
        z: &mut f32,
        angle: &mut f32,
        c: &mut dyn TerrainWaveCalls,
    ) -> bool {
        let dist = *crate::water_wave::K_DIST_FROM_SHORE_TO_WAVE_START_LOCATION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let max_diff = k_wave_max_orientation_difference();
        let mean = c.mean_wave_orientation();
        let (ax, az) = self.wave_vertex_pos(dq[i64::from(a).wrap::<usize>()]);
        let (bx, bz) = self.wave_vertex_pos(dq[i64::from(b).wrap::<usize>()]);
        let dx = bx - ax;
        let t = atan2f(bz - az, dx) + K_TWO_PI;
        let t = (if K_TWO_PI <= t { t + -K_TWO_PI } else { t }) + K_HALF_PI;
        let t = if K_TWO_PI <= t { -K_TWO_PI + t } else { t };
        *angle = t;
        if let Some(mean) = mean {
            let d = (t - mean).abs();
            let d = if K_PI < d { K_TWO_PI - d } else { d };
            if d > max_diff && K_TWO_PI - d > max_diff {
                return false;
            }
        }
        let mid = a.wrapping_add(b) / 2;
        let (mx, mz) = self.wave_vertex_pos(dq[i64::from(mid).wrap::<usize>()]);
        *x = mx - cosf(t) * dist;
        let s = sinf(*angle);
        let zz = mz - s * dist;
        *z = zz;
        c.is_good_wave_producer_location(*x, zz, *angle)
    }

    /// Updates the wave producers. See [`Self::update_wave_producers_with`].
    pub fn update_wave_producers(&self) {
        self.update_wave_producers_with(&mut TerrainSelfCalls(self));
    }

    /// Does nothing if there is no wave or no room for more producers.
    /// Otherwise detects the shore vertices. For each vertex flagged as shore (bit 0x10) and not yet tracked (bit 0x1), row by row, walks the shore from it with mask 1. The walk uses a window [lo, hi) starting at [0, w/16), where w = round(kMaxWaveWidth * 1.5). A failed try or a failed `AddProducer` shifts both bounds by w/32. A producer moves lo to hi + gap/16 and hi to lo + w/16, where gap = round(kInterWaveGap). The walk stops at the first hi >= len.
    /// Reaching the maximum producer count ends everything. Finally bit 0x1 is cleared on every vertex.
    pub fn update_wave_producers_with(&self, c: &mut dyn TerrainWaveCalls) {
        let Some((mut count, max_count)) = c.wave_producer_counts() else { return };
        if count >= max_count {
            return;
        }
        // The `+ 12582912.0` rounding of the original (as CreateFromGrayScaleImage's).
        let gap = gray_image_floor(k_inter_wave_gap());
        let width = *crate::water_wave::K_MAX_WAVE_WIDTH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let gap_span = gray_image_floor(width * 1.5f32);
        c.detect_shore_vertices();
        let mut rows_left = self.vert_count_z.get();
        'all: {
            if rows_left == 0 {
                break 'all;
            }
            let step_small = gap / 16;
            let mut lo = gap_span / 16;
            let shift = gap_span / 32;
            let mut row_len = self.vert_count_x.get();
            let saved17 = lo;
            let mut row: u32 = 0;
            let mut row_nonzero = row_len;
            loop {
                if row_nonzero != 0 {
                    // `imull` then `movslq`: the row start sign extended, then a 64-bit index.
                    let mut vert_idx = i64::from(row_len.wrapping_mul(row).cast_signed());
                    let mut col: u32 = 0;
                    loop {
                        let flags = self.vertices.borrow()[vert_idx.wrap::<usize>()].flags;
                        if flags & 0x11 == 16 {
                            let mut dq = VecDeque::new();
                            c.get_shore_starting_at_vert(vert_idx.trunc::<i32>(), &mut dq, 1);
                            let shore_len = dq.len().trunc::<i32>();
                            let mut hi: i32 = 0;
                            let (mut x, mut z, mut a) = (0.0f32, 0.0f32, 0.0f32);
                            while lo < shore_len {
                                let ok = self
                                    .try_to_create_wave_producer_for_shore_with(&dq, hi, lo, &mut x, &mut z, &mut a, c)
                                    && c.add_producer(x, z, a);
                                if ok {
                                    count = count.wrapping_add(1);
                                    if count >= max_count {
                                        break 'all;
                                    }
                                    hi = lo.wrapping_add(step_small);
                                    lo = hi.wrapping_add(saved17);
                                } else {
                                    hi = hi.wrapping_add(shift);
                                    lo = lo.wrapping_add(shift);
                                }
                            }
                            row_len = self.vert_count_x.get();
                            lo = saved17;
                        }
                        col += 1;
                        vert_idx += 1;
                        if col >= row_len {
                            break;
                        }
                    }
                    rows_left = self.vert_count_z.get();
                    row_nonzero = row_len;
                }
                row += 1;
                if row >= rows_left {
                    break;
                }
            }
        }
        let n = self.vertex_count.get();
        let mut v = self.vertices.borrow_mut();
        for i in 0..n {
            v[i as usize].flags &= 0xfffe;
        }
    }

    /// Returns false if there is no wave object. Otherwise calls [`Self::is_good_wave_producer_location_with`] with kWaveSeaTravelDist, kMaxWaveWidth and kMaxWaveTravelDist.
    pub fn is_good_wave_producer_location(&self, x: f32, z: f32, angle: f32) -> bool {
        if self.water_wave.borrow().is_none() {
            return false;
        }
        let rd = |m: &Mutex<f32>| *m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let sea = rd(&crate::water_wave::K_WAVE_SEA_TRAVEL_DIST);
        let width = rd(&crate::water_wave::K_MAX_WAVE_WIDTH);
        let travel = rd(&crate::water_wave::K_MAX_WAVE_TRAVEL_DIST);
        self.is_good_wave_producer_location_with(x, z, angle, sea, width, travel)
    }

    /// Builds a rectangle of half width `width * 0.5` from (x, z) to the sea along `angle`. It must lie inside the world and have at least 80% sea vertices.
    /// Then the same rectangle, with its far side (points 0 and 3) moved to `travel`, must lie inside the world and have at least 10% land vertices.
    /// Float operations run in a fixed order so results match exactly. Uses `sincosf` from `framework::x86_libm`, bit for bit.
    pub fn is_good_wave_producer_location_with(
        &self,
        x: f32,
        z: f32,
        angle: f32,
        sea: f32,
        width: f32,
        travel: f32,
    ) -> bool {
        let half = width * 0.5;
        let (s5, c5) = sincosf(K_HALF_PI + angle);
        let dx = c5 * half;
        let dz = half * s5;
        let (s8, c8) = sincosf(angle);
        let fx = sea * c8 + x;
        let fz = sea * s8 + z;
        let mut pts = [
            GridPoint { x: x + dx, y: z + dz },
            GridPoint { x: fx + dx, y: fz + dz },
            GridPoint { x: fx - dx, y: fz - dz },
            GridPoint { x: x - dx, y: z - dz },
        ];
        if !self.wave_rect_inside(&pts) || !self.compute_boolean_fn_for_rect(&pts, Terrain::is_sea_vertex, 0.8) {
            return false;
        }
        let bx = travel * c8 + x;
        let bz = s8 * travel + z;
        pts[0] = GridPoint { x: dx + bx, y: dz + bz };
        pts[3] = GridPoint { x: bx - dx, y: bz - dz };
        if !self.wave_rect_inside(&pts) {
            return false;
        }
        self.compute_boolean_fn_for_rect(&pts, Terrain::is_land_vertex_by_index, 0.1)
    }

    /// The bounds check for a wave producer location: each point needs 0 <= x < world size in x and
    /// 0 <= z < world size in z (NaN passes, as the `!(a < b)` tests do).
    fn wave_rect_inside(&self, pts: &[GridPoint<f32>; 4]) -> bool {
        let (w, h) = (self.world_size_x.get(), self.world_size_z.get());
        pts.iter().all(|p| !(p.x < 0.0) && !(p.x >= w) && !(p.y < 0.0) && !(p.y >= h))
    }
}

// Altitude, water-level and normal getters.

/// Class ID of the terrain. See [`get_gz_clsid`].
pub const CLSID_TERRAIN: u32 = 0xe98f_9525;

impl Terrain {
    /// floor(z / 16) * 0x50 + floor(x / 16), unsigned and without clamping: the vertex index of
    /// GetWaterLevel(float, float), `GetSedimentValue` and `GetLerpedWaterLevel`.
    fn vertex_under(&self, x: f32, z: f32) -> usize {
        let cx = gray_image_floor(x * 0.0625).cast_unsigned();
        let cz = gray_image_floor(z * 0.0625).cast_unsigned();
        cz.wrapping_mul(self.vert_count_x.get()).wrapping_add(cx) as usize
    }

    /// Returns the terrain's class ID, 0xe98f9525.
    pub fn get_gz_clsid(&self) -> u32 {
        CLSID_TERRAIN
    }

    /// Returns the water surface display state.
    pub fn get_water_surface_display_state(&self) -> bool {
        self.water_surface_display_state.get() != 0
    }

    /// Returns the sea level.
    pub fn get_sea_level(&self) -> f32 {
        self.sea_level.get()
    }

    /// Ends a long terrain operation by posting message 0x6a3b0afd (1782254333) with zero data.
    pub fn end_long_terrain_operation(&self) {
        self.post_message_a(1_782_254_333, 0, 0, 0, 0);
    }

    /// Returns 0 outside `LocationIsInBounds`. Otherwise finds the cell (floor of x/16 and z/16, clamped to the cell-count limits) and the triangle of the point: the (0,1) vertex if the z offset is at least the x offset, else the (1,0) vertex. The result is `((h11 - hk) * min + (hk - h00) * max) * 0.0625 + h00`.
    /// B0425 (wontfix): every cell splits along the same diagonal, chosen by the geometry test alone and never by the heights, so steep ridges get saw-tooth edges. A community fix (sc4-djem-fix) picks the diagonal with the smaller height discontinuity. That would change the altitudes the simulation reads, and the Mac build never loaded those DLLs. Deliberately left as it is.
    pub fn get_altitude(&self, x: f32, z: f32) -> f32 {
        if !self.location_is_in_bounds(x, z) {
            return 0.0;
        }
        let cx = (gray_image_floor(x * 0.0625).cast_unsigned()).min(self.last_cell_x.get());
        let cz = (gray_image_floor(z * 0.0625).cast_unsigned()).min(self.last_cell_z.get());
        let w = self.vert_count_x.get();
        let v = self.vertices.borrow();
        let h = |k: u32| v[k as usize].altitude;
        let h00 = h(w.wrapping_mul(cz).wrapping_add(cx));
        let fx = x - cx.to_f32_lossy() * 16.0;
        let fz = z - cz.to_f32_lossy() * 16.0;
        let row1 = cz.wrapping_add(1).wrapping_mul(w).wrapping_add(cx);
        let h11 = h(row1.wrapping_add(1));
        let k = if fz >= fx { row1 } else { w.wrapping_mul(cz).wrapping_add(cx).wrapping_add(1) };
        let hi = if fx <= fz { fz } else { fx };
        let lo = if fz >= fx { fx } else { fz };
        let hk = h(k);
        ((h11 - hk) * lo + (hk - h00) * hi) * 0.0625 + h00
    }

    /// Returns 0 unless the index is below the stored count (unsigned compare).
    pub fn get_altitude_by_index(&self, i: i32) -> f32 {
        if self.vertex_count.get() <= i.cast_unsigned() {
            return 0.0;
        }
        self.vertices.borrow()[i64::from(i).wrap::<usize>()].altitude
    }

    /// Returns 0 outside the grid's x and z sizes (unsigned compares).
    pub fn get_altitude_at_vertex(&self, x: i32, z: i32) -> f32 {
        let w = self.vert_count_x.get();
        if w <= x.cast_unsigned() || self.vert_count_z.get() <= z.cast_unsigned() {
            return 0.0;
        }
        self.vertices.borrow()[w.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize].altitude
    }

    /// Returns the altitude at the vertex nearest the point, with x/16 and z/16 rounded to nearest even. Returns 0 outside `LocationIsInBounds`.
    pub fn get_altitude_at_nearest_grid(&self, x: f32, z: f32) -> f32 {
        if !self.location_is_in_bounds(x, z) {
            return 0.0;
        }
        let ix = (x * 0.0625 + 12_582_912.0f32).to_bits();
        let iz = (z * 0.0625 + 12_582_912.0f32).to_bits();
        let k = ix
            .wrapping_add(iz.wrapping_sub(0x4b40_0000).wrapping_mul(self.vert_count_x.get()))
            .wrapping_sub(0x4b40_0000);
        self.vertices.borrow()[k as usize].altitude
    }

    /// Returns the altitude plus water depth for vertex index `i`. Returns 0 unless `i` is below the stored count.
    pub fn get_water_level_by_index(&self, i: i32) -> f32 {
        if self.vertex_count.get() <= i.cast_unsigned() {
            return 0.0;
        }
        let k = i64::from(i).wrap::<usize>();
        let a = self.vertices.borrow()[k].altitude;
        a + self.water().water.borrow()[k].depth
    }

    /// Returns the altitude plus water depth of the vertex at floor(x/16), floor(z/16). Returns 0 outside `LocationIsInBounds`.
    pub fn get_water_level(&self, x: f32, z: f32) -> f32 {
        if !self.location_is_in_bounds(x, z) {
            return 0.0;
        }
        let k = self.vertex_under(x, z);
        let a = self.vertices.borrow()[k].altitude;
        a + self.water().water.borrow()[k].depth
    }

    /// Returns the water depth field of the vertex's water info for index `i`. Returns 0 unless `i` is below the stored count.
    pub fn get_water_depth_at_vertex_by_index(&self, i: i32) -> f32 {
        if self.vertex_count.get() <= i.cast_unsigned() {
            return 0.0;
        }
        self.water().water.borrow()[i64::from(i).wrap::<usize>()].depth
    }

    /// Returns the water depth at grid vertex (x, z). Returns 0 outside the grid's x and z sizes.
    pub fn get_water_depth_at_vertex(&self, x: i32, z: i32) -> f32 {
        let w = self.vert_count_x.get();
        if w <= x.cast_unsigned() || self.vert_count_z.get() <= z.cast_unsigned() {
            return 0.0;
        }
        self.water().water.borrow()[w.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize].depth
    }

    /// Largest of altitude + max(0, depth) over the cell's four corners, checked in the order (0,0), (0,1), (1,1), (1,0); 0 outside the cell grid.
    pub fn get_max_surface_level(&self, x: u32, z: u32) -> f32 {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return 0.0;
        }
        let w = self.vert_count_x.get().cast_signed();
        let k = z.wrapping_mul(w.cast_unsigned()).wrapping_add(x).cast_signed();
        let v = self.vertices.borrow();
        let sw = self.water();
        let water = sw.water.borrow();
        let level = |i: i32| {
            let d = water[i64::from(i).wrap::<usize>()].depth;
            (if 0.0 > d { 0.0 } else { d }) + v[i64::from(i).wrap::<usize>()].altitude
        };
        let l00 = level(k);
        let l01 = level(k.wrapping_add(w));
        let m = if l01 > l00 { l01 } else { l00 };
        let l11 = level(w.wrapping_add(k).wrapping_add(1));
        let m = if l11 > m { l11 } else { m };
        let l10 = level(w.wrapping_add(k).wrapping_add(1).wrapping_sub(w));
        if l10 > m { l10 } else { m }
    }

    /// Sediment value of the vertex at floor(x/16), floor(z/16); 0 outside the terrain bounds.
    pub fn get_sediment_value(&self, x: f32, z: f32) -> f32 {
        if !self.location_is_in_bounds(x, z) {
            return 0.0;
        }
        let k = self.vertex_under(x, z);
        self.water().water.borrow()[k].sediment
    }

    /// Packs bits 5-6, 9 and 13 of the vertex flags into bits 0-1, 2 and 3 of the result.
    pub fn get_terrain_cell_flags(&self, x: u32, z: u32) -> u32 {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return 0;
        }
        let k = z.wrapping_mul(self.vert_count_x.get()).wrapping_add(x).cast_signed();
        let f = u32::from(self.vertices.borrow()[i64::from(k).wrap::<usize>()].flags);
        (f >> 10 & 8) | (f >> 7 & 4) | (f >> 5 & 3)
    }

    /// Writes the vertex's normal components into `out`; `out` is left untouched outside the vertex grid.
    pub fn get_vertex_normal(&self, x: u32, z: u32, out: &mut Vector3) {
        let w = self.vert_count_x.get();
        if w <= x || self.vert_count_z.get() <= z {
            return;
        }
        let v = self.vertices.borrow();
        let n = &v[w.wrapping_mul(z).wrapping_add(x) as usize].normal_and_color;
        out.x = f32::from_bits(n[0]);
        out.y = f32::from_bits(n[1]);
        out.z = f32::from_bits(n[2]);
    }

    /// Writes the altitudes of the cell's four corners in the order (0,0), (0,1), (1,1), (1,0); `out` is left untouched outside the cell grid.
    pub fn get_cell_corner_altitudes(&self, x: u32, z: u32, out: &mut [f32; 4]) {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return;
        }
        let w = self.vert_count_x.get();
        let v = self.vertices.borrow();
        let k = z.wrapping_mul(w).wrapping_add(x);
        out[0] = v[k as usize].altitude;
        out[1] = v[k.wrapping_add(w) as usize].altitude;
        let k1 = k.wrapping_add(1);
        out[2] = v[k1.wrapping_add(w) as usize].altitude;
        out[3] = v[k1 as usize].altitude;
    }

    /// The loop of GetAltitudes/GetWaterDepths: rows y1..=y2 (out advances `row` per row),
    /// columns x1..=x2 (`col` apart); nothing when x2 < x1 or y2 < y1 (`(dz | dx) < 0`).
    fn copy_vertex_rect(&self, r: &GridRect<i32>, out: &mut [f32], row: i64, col: i64, get: impl Fn(usize) -> f32) {
        let dx = r.x2.wrapping_sub(r.x1);
        let mut dz = r.y2.wrapping_sub(r.y1);
        if (dz | dx) < 0 {
            return;
        }
        let w = self.vert_count_x.get().cast_signed();
        let mut base = r.y1.wrapping_mul(w).wrapping_add(r.x1);
        let n = r.x2.wrapping_add(1).wrapping_sub(r.x1);
        let mut o: i64 = 0;
        loop {
            for c in 0..n {
                let k = (i64::from(c.cast_unsigned()) + i64::from(base)).wrap::<usize>();
                out[(o + i64::from(c.cast_unsigned()) * col).wrap::<usize>()] = get(k);
            }
            base = base.wrapping_add(w);
            o += row;
            let more = dz != 0;
            dz = dz.wrapping_sub(1);
            if !more {
                break;
            }
        }
    }

    /// Fills `out` with the altitudes of the rectangle; `row` and `col` are the strides of `out` in floats.
    pub fn get_altitudes(&self, r: &GridRect<i32>, out: &mut [f32], row: i64, col: i64) {
        let v = self.vertices.borrow();
        self.copy_vertex_rect(r, out, row, col, |k| v[k].altitude);
    }

    /// As `get_altitudes`, but returns water depths.
    pub fn get_water_depths(&self, r: &GridRect<i32>, out: &mut [f32], row: i64, col: i64) {
        let sw = self.water();
        let water = sw.water.borrow();
        self.copy_vertex_rect(r, out, row, col, |k| water[k].depth);
    }

    /// Normal of the cell triangle under the point: the (0,0), (0,1), (1,1) triangle when the z offset is at least the x offset, otherwise the other one. The result is `(nx, 256, nz)` normalised. `out` is left untouched outside the terrain area.
    pub fn get_face_normal(&self, x: f32, z: f32, out: &mut Vector3) {
        if x < 0.0 || z < 0.0 || x >= self.world_size_x.get() || z >= self.world_size_z.get() {
            return;
        }
        let cx = gray_image_floor(x * 0.0625).cast_unsigned();
        let cz = gray_image_floor(0.0625 * z).cast_unsigned();
        let fx = x - cx.to_f32_lossy() * 16.0;
        let fz = z - cz.to_f32_lossy() * 16.0;
        let w = self.vert_count_x.get();
        let v = self.vertices.borrow();
        let h = |k: u32| v[k as usize].altitude;
        let h00 = h(w.wrapping_mul(cz).wrapping_add(cx));
        let row1 = cz.wrapping_add(1).wrapping_mul(w).wrapping_add(cx);
        let d11 = h(row1.wrapping_add(1)) - h00;
        let (nx, nz_alt, nx_scaled);
        if fz >= fx {
            nx_scaled = (h(row1) - h00) * 16.0;
            nx = nx_scaled - 16.0 * d11;
            nz_alt = 0.0 * d11;
        } else {
            let d10 = h(w.wrapping_mul(cz).wrapping_add(cx.wrapping_add(1))) - h00;
            let nx_alt = 0.0 * d11;
            nz_alt = d10 * 16.0;
            nx = nx_alt - nz_alt;
            nx_scaled = d11 * 16.0;
        }
        let nz = nz_alt - nx_scaled;
        let s = K_ONE / (nx * nx + 65536.0 + nz * nz).sqrt();
        out.x = nx * s;
        out.y = s * 256.0;
        out.z = nz * s;
    }
}

/// Exemplar IDs for each brush type, indexed by brush type.
pub const EXEMPLAR_ID_FOR_BRUSH_TYPE: [u32; 8] =
    [0xea31_2ef9, 0xca31_3035, 0xea31_2f77, 0x2a31_2f97, 0xea31_3bb9, 0x8a31_301c, 0x2a31_304e, 0];

/// `DoFloodFlowStep`'s static local `kFloodDryStartIteration` (350, set under __`cxa_guard`).
const K_FLOOD_DRY_START_ITERATION: i32 = 350;

/// The message `DoFloodFlowStep` posts (1737387578), with the packed flood rectangle.
pub const MSG_FLOOD_FLOW_STEP: u32 = <msg::RectChangedB as MessageId>::ID;

thread_local! {
    /// Texture resource IDs for high cliffs, low cliffs and beaches. The misc texture loader fills index 0, the single terrain type.
    static MISC_TEX_RES_IDS: Cell<[u32; 3]> = const { Cell::new([0; 3]) };
}

/// High-cliff texture resource ID for terrain type 0.
pub fn s_high_cliff_tex_res_ids() -> u32 {
    MISC_TEX_RES_IDS.with(|c| c.get()[0])
}

/// Low-cliff texture resource ID for terrain type 0.
pub fn s_low_cliff_tex_res_ids() -> u32 {
    MISC_TEX_RES_IDS.with(|c| c.get()[1])
}

/// Beach texture resource ID for terrain type 0.
pub fn s_beach_tex_res_ids() -> u32 {
    MISC_TEX_RES_IDS.with(|c| c.get()[2])
}

fn set_misc_tex_res_id(k: usize, v: u32) {
    MISC_TEX_RES_IDS.with(|c| {
        let mut a = c.get();
        a[k] = v;
        c.set(a);
    });
}

/// Cell index for `v` (already divided by 16): the nearest integer to `v - 0.5`, moved up by one when `v` is exactly the next integer.
fn lerp_cell(v: f32) -> u32 {
    let b = (v + -0.5f32 + 12_582_912.0f32).to_bits();
    let r = b.wrapping_sub(0x4b40_0000);
    let r1 = b.wrapping_add(0xb4c0_0001);
    if (r1.cast_signed()).to_f32_lossy() == v { r1 } else { r }
}

impl Terrain {
    /// After 500 steps, clears the flood counter and restores the saved water levels.
    /// Otherwise, over the flood rectangle (bounds re-read each step):
    /// - After 350 steps the depth relaxes toward the saved level: `(d - temp) * -0.01 + d`.
    /// - Off the outer columns and rows, water flows to the neighbour with the lowest water level, by half the level difference (at most the depth; none if no neighbour is lower).
    /// - On the outer columns and rows, all the water drains.
    ///   Water poured onto a neighbour only stays there above sea level.
    ///   Then pads the rectangle by 1 and increments the step counter.
    ///   Always posts message 0x678e6e3a with `((x1 << 16) + x2, (y1 << 16) + y2)` and returns a redisplay of the rectangle without the full-refresh flag.
    pub fn do_flood_flow_step(&self) -> u64 {
        if self.flood_step.get() >= 501 {
            self.flood_started.set(0);
            let mut r = self.terrain_rect.get();
            self.restore_water_levels_from_temp_array(&mut r);
            self.terrain_rect.set(r);
        } else {
            let sw = self.water();
            let w = self.vert_count_x.get();
            let mut z = self.flood_rect.get().y1;
            while z < self.flood_rect.get().y2 {
                let mut x = self.flood_rect.get().x1;
                let mut i = w.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()).cast_signed();
                while x < self.flood_rect.get().x2 {
                    let k = i64::from(i).wrap::<usize>();
                    if self.flood_step.get() > K_FLOOD_DRY_START_ITERATION {
                        let t = self.water_levels_temp.borrow()[k];
                        let mut wa = sw.water.borrow_mut();
                        let d = wa[k].depth;
                        wa[k].depth = (d - t) * -0.01f32 + d;
                    }
                    let q = (i.cast_unsigned()) / w;
                    let rem = (i.cast_unsigned()).wrapping_sub(q.wrapping_mul(w));
                    let flow = if rem != 0
                        && w <= i.cast_unsigned()
                        && rem != self.cell_count_x.get().cast_unsigned()
                        && q != self.cell_count_z.get().cast_unsigned()
                    {
                        let n = self.get_neighbor_with_lowest_water_level(i);
                        if n < 0 {
                            None
                        } else {
                            let j = self.neighbor_offsets.get()[n.wrap::<usize>()].wrapping_add(i);
                            let jk = i64::from(j).wrap::<usize>();
                            let v = self.vertices.borrow();
                            let wa = sw.water.borrow();
                            let d = wa[k].depth;
                            let half = (v[k].altitude + d - (wa[jk].depth + v[jk].altitude)) * 0.5f32;
                            Some((if half > d { d } else { half }, j))
                        }
                    } else {
                        Some((sw.water.borrow()[k].depth, -1))
                    };
                    if let Some((amount, j)) = flow
                        && amount > 0.0
                    {
                        let mut wa = sw.water.borrow_mut();
                        if j >= 0 {
                            let jk = i64::from(j).wrap::<usize>();
                            if self.vertices.borrow()[jk].altitude > self.sea_level.get() {
                                wa[jk].depth += amount;
                            }
                        }
                        wa[k].depth -= amount;
                    }
                    x += 1;
                    i = i.wrapping_add(1);
                }
                z += 1;
            }
            let mut r = self.flood_rect.get();
            self.pad_rectangle(&mut r, 1);
            self.flood_rect.set(r);
            self.flood_step.set(self.flood_step.get().wrapping_add(1));
        }
        let r = self.flood_rect.get();
        let d1 = u64::from(r.x1.wrapping_shl(16).wrapping_add(r.x2).cast_unsigned());
        let d2 = u64::from(r.y1.wrapping_shl(16).wrapping_add(r.y2).cast_unsigned());
        self.post_message_a(MSG_FLOOD_FLOW_STEP, d1, d2, 0, 0);
        u64::from(self.redisplay_terrain_rect(false, true, &r, 0))
    }

    /// For each row from y1 through y2, asks the lighting manager for the terrain vertex colours across x1 to x2, passing the count `x2 + (1 - x1)`. Normals and colours are written with a stride of 36 bytes.
    /// Panics if there is no lighting manager.
    pub fn do_lighting(&self, r: &GridRect<i32>) {
        let lm = ctx().lighting_manager();
        self.do_lighting_with(&*lm, r);
    }

    /// The body of `do_lighting`, with the lighting manager supplied by the caller.
    pub fn do_lighting_with(&self, lm: &dyn LightingManagerInterface, r: &GridRect<i32>) {
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        loop {
            let k = (self.vert_count_x.get().cast_signed()).wrapping_mul(z).wrapping_add(r.x1);
            let count = r.x2.wrapping_add(1i32.wrapping_sub(r.x1));
            let n = count.max(0) as usize;
            let start = k.max(0) as usize;
            // The lighting manager may read the terrain (the haze looks up altitudes), so no borrow of the
            // vertices is held across its call: normals and colour records go through local buffers.
            let (normals, mut records) = {
                let v = self.vertices.borrow();
                let end = (start + n).min(v.len());
                let row = v.get(start..end).unwrap_or(&[]);
                let records: Vec<u8> = row.iter().flat_map(TVertex::colour_record).collect();
                let normals: Vec<Vector3> = row
                    .iter()
                    .map(|t| {
                        Vector3::new(
                            f32::from_bits(t.normal_and_color[0]),
                            f32::from_bits(t.normal_and_color[1]),
                            f32::from_bits(t.normal_and_color[2]),
                        )
                    })
                    .collect();
                (normals, records)
            };
            if !normals.is_empty() {
                // Every vertex gets its whole six-byte colour record, as the original's records 36 bytes apart do;
                // the count never runs past the buffers.
                let lit = i32::try_from(normals.len()).unwrap_or(i32::MAX);
                lm.get_terrain_vertex_colors(
                    z,
                    r.x1,
                    lit,
                    normals.as_ptr(),
                    12,
                    records.as_mut_ptr(),
                    COLOUR_RECORD_BYTES as i32,
                );
                let mut v = self.vertices.borrow_mut();
                for (i, record) in records.chunks_exact(COLOUR_RECORD_BYTES).enumerate() {
                    v[start + i].set_colour_record(record.try_into().expect("a whole colour record"));
                }
            }
            let more = z < r.y2;
            z = z.wrapping_add(1);
            if !more {
                break;
            }
        }
        // This exists only in Avenue: the open city's seamless edge colours follow every relight of its stored ones.
        self.light_seam_edges(lm, r);
    }

    /// Runs once. Counts the flora types from the flora simulator, sizes the brush list to that count and fills it. Then removes, in order, each type whose flora flags do not have the low two bits equal to 2, decrementing the count for each removal.
    pub fn init_flora_brush_info(&self) {
        if self.flora_type_count.get() != 0 {
            return;
        }
        let flora = self.flora_sim.borrow().clone().expect("cSTETerrain+0x148 (flora simulator)");
        let mut n = self.flora_type_count.get();
        flora.get_all_flora_types(None, &mut n);
        self.flora_type_count.set(n);
        self.flora_types.borrow_mut().resize(n as usize, 0);
        {
            let mut v = self.flora_types.borrow_mut();
            let mut n = self.flora_type_count.get();
            flora.get_all_flora_types(Some(&mut v[..]), &mut n);
            self.flora_type_count.set(n);
        }
        if self.flora_type_count.get() == 0 {
            return;
        }
        let mut i = 0u32;
        loop {
            let ty = self.flora_types.borrow()[i as usize];
            let data = flora.get_static_flora_data(ty).expect("GetStaticFloraData (the original dereferences it)");
            let flags = data.flags;
            if flags & 3 == 2 {
                i += 1;
            } else {
                self.flora_types.borrow_mut().remove(i as usize);
                self.flora_type_count.set(self.flora_type_count.get().wrapping_sub(1));
            }
            if i >= self.flora_type_count.get() {
                break;
            }
        }
    }

    /// Sum of the altitudes over the rectangle (inclusive), row by row. Returns 0 if a corner lies outside the vertex grid or y1 > y2.
    pub fn get_altitude_check_sum(&self, r: &GridRect<i32>) -> f32 {
        let w = self.vert_count_x.get();
        let h = self.vert_count_z.get();
        if w <= r.x1.cast_unsigned()
            || h <= r.y1.cast_unsigned()
            || w <= r.x2.cast_unsigned()
            || h <= r.y2.cast_unsigned()
            || r.y1 > r.y2
        {
            return 0.0;
        }
        let v = self.vertices.borrow();
        let mut sum = 0.0f32;
        let mut start = (r.y1.cast_unsigned()).wrapping_mul(w).wrapping_add(r.x1.cast_unsigned()).cast_signed();
        let mut y = i64::from(r.y1);
        loop {
            let row = w.wrapping_mul(y.trunc::<u32>());
            let first = row.wrapping_add(r.x1.cast_unsigned()).cast_signed();
            let last = row.wrapping_add(r.x2.cast_unsigned()).cast_signed();
            if first <= last {
                let mut b = i64::from(start) - 1;
                let mut p = i64::from(start).wrap::<usize>();
                loop {
                    sum += v[p].altitude;
                    b += 1;
                    p += 1;
                    if b >= i64::from(last) {
                        break;
                    }
                }
            }
            start = start.wrapping_add(w.cast_signed());
            let more = y < i64::from(r.y2);
            y += 1;
            if !more {
                break;
            }
        }
        sum
    }

    /// Writes the exemplar ID for the brush type into `out`. Returns false only for type 7.
    pub fn get_brush_exemplar_id(&self, ty: TerrainBrushTypes, out: &mut u32) -> bool {
        *out = EXEMPLAR_ID_FOR_BRUSH_TYPE[ty.0 as usize];
        ty.0 != 7
    }

    /// Brush cost per application, truncated from the brush's description to a signed integer. Brushes not in the brush map cost 32.
    pub fn get_cost_per_brush_application(&self, brush: u32) -> i64 {
        let i = i64::from(self.brush_index.get()).wrap::<usize>();
        with_statics(|s| s.brush_description_map.get(&brush).map(|d| f2l(d.costs[i]))).unwrap_or(32)
    }

    /// Does nothing outside the terrain bounds. Otherwise interpolates the vertex normals of the cell under the point: first along x on both rows, then along z, and scales the result to unit length.
    pub fn get_lerped_normal(&self, x: f32, z: f32, out: &mut Vector3) {
        if !self.location_is_in_bounds(x, z) {
            return;
        }
        let xs = x * 0.0625;
        let zs = z * 0.0625;
        let ix = lerp_cell(xs);
        let iz = lerp_cell(zs);
        let fx = xs - i64::from(ix).to_f32_lossy();
        let fz = zs - i64::from(iz).to_f32_lossy();
        let w = self.vert_count_x.get();
        let k = iz.wrapping_mul(w).wrapping_add(ix);
        let v = self.vertices.borrow();
        let n = |i: u32| {
            let f = &v[i as usize].normal_and_color;
            [f32::from_bits(f[0]), f32::from_bits(f[1]), f32::from_bits(f[2])]
        };
        let n00 = n(k);
        let n10 = n(k.wrapping_add(1));
        let n01 = n(k.wrapping_add(w));
        let n11 = n(k.wrapping_add(1).wrapping_add(w));
        let mut r = [0.0f32; 3];
        for c in 0..3 {
            let a = (n10[c] - n00[c]) * fx + n00[c];
            let b = (n11[c] - n01[c]) * fx + n01[c];
            r[c] = (b - a) * fz + a;
        }
        let s = K_ONE / (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
        out.x = r[0] * s;
        out.y = r[1] * s;
        out.z = s * r[2];
    }

    /// 0 outside the terrain bounds. Otherwise interpolates the water level (altitude plus water depth) of the cell's four corners under the point: first along x on both rows, then along z.
    pub fn get_lerped_water_level(&self, x: f32, z: f32) -> f32 {
        if !self.location_is_in_bounds(x, z) {
            return 0.0;
        }
        let xs = x * 0.0625;
        let zs = z * 0.0625;
        let ix = lerp_cell(xs);
        let iz = lerp_cell(zs);
        let w = self.vert_count_x.get();
        let k = w.wrapping_mul(iz).wrapping_add(ix) as usize;
        let fx = xs - i64::from(ix).to_f32_lossy();
        let fz = zs - i64::from(iz).to_f32_lossy();
        let v = self.vertices.borrow();
        let sw = self.water();
        let wa = sw.water.borrow();
        let lvl = |i: usize| v[i].altitude + wa[i].depth;
        let w = w as usize;
        let l00 = lvl(k);
        let l10 = lvl(k + 1);
        let l01 = lvl(k + w);
        let l11 = lvl(k + w + 1);
        let a = (l10 - l00) * fx + l00;
        let b = (l11 - l01) * fx + l01;
        (b - a) * fz + a
    }

    /// Returns whether plumbing info is displayed.
    pub fn get_plumbing_info_display_state(&self) -> bool {
        sb_display_plumbing_info()
    }

    /// Writes the UI element data from the brush's description into `out`. Returns false, leaving `out` untouched, for brushes not in the brush map.
    pub fn get_ui_elements_for_brush(&self, brush: u32, out: &mut TerrainUIElementsForBrush) -> bool {
        match with_statics(|s| s.brush_description_map.get(&brush).map(|d| d.ui)) {
            Some(ui) => {
                *out = ui;
                true
            }
            None => false,
        }
    }

    /// Returns the view, or None if there is none. The port has no separate view-interface type, so this returns the view itself.
    pub fn get_view(&self) -> Option<Rc<RefCell<crate::terrain_view3_d::TerrainView3D>>> {
        self.terrain_view.borrow().clone()
    }

    /// Reads the property as a list of unsigned ints. Returns true and copies both values only when the list has exactly two entries.
    pub fn get_effect_id_property(h: &dyn PropertyHolderInterface, id: u32, out: &mut [u32; 2]) -> bool {
        let mut v = Vec::new();
        if r_o0_19d::prop_vec_u32(h, id, &mut v) && v.len() == 2 {
            out[0] = v[0];
            out[1] = v[1];
            return true;
        }
        false
    }
}

/// Type ID of the brush texture resources that `apply_brush_components` loads. The resource key pairs it with the component's ID, and the lookup uses interface ID 448072767.
pub const BRUSH_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const BRUSH_TEXTURE_GROUP: u32 = 0x891b_0e1a;
pub const IID_BRUSH_TEXTURE: u32 = 0x1ab5_0c3f;

/// 2*pi as `ApplyBrushComponents` has it (6.2831855f).
const BRUSH_TWO_PI: f32 = 6.283_185_5;

impl Terrain {
    /// Index of the vertex at (x, z): z times the row width plus x.
    pub fn get_vert_index(&self, x: i32, z: i32) -> i32 {
        z.wrapping_mul(self.vert_count_x.get().cast_signed()).wrapping_add(x)
    }

    /// Loads the brush texture resource for `instance` from the persistent resource manager, then reads its width, height and level-0 texels. Returns None if the resource is not found.
    fn load_brush_texture(&self, instance: u32) -> Option<Rc<BrushTexture>> {
        let key =
            PersistResourceKey { type_id: BRUSH_TEXTURE_TYPE, group_id: BRUSH_TEXTURE_GROUP, instance_id: instance };
        let mut out = None;
        if !ctx().rm().get_resource(&key, IID_BRUSH_TEXTURE, &mut out, 0, None) {
            return None;
        }
        let res = out.and_then(|f| f.role::<dyn ResTexture>()).expect("GetResource(0x1ab50c3f): cIS3DResTexture");
        // SAFETY: GetBufInfo hands out the buffer info embedded in the resource, alive while `res` is.
        let info = unsafe { &*res.get_buf_info() };
        Some(Rc::new(BrushTexture {
            width: info.width,
            height: info.height,
            pixels: info.level_data.first().map_or_default(|d| d.to_vec()),
        }))
    }

    /// Does nothing when the cell under the brush is outside the vertex grid. Otherwise builds the brush context: centre, previous point, level (the parameter's level, or the terrain's default when negative) and altitude.
    /// The turning angle is randomised so that one turn in five goes backwards. The stroke direction is set when the brush moved.
    /// For each component: loads its texture (a failed load stops everything), sets strength and size from the level, applies the brush function by type over the texture or a square, runs the post operation, and unions the affected rectangle into the dirty rectangle.
    pub fn apply_brush_components(&self, d: &mut TBrushDescription, p: &mut av_iface::TerrainBrushParameters) {
        let x = f2i(p.x * 0.0625);
        if self.vert_count_x.get() <= x.cast_unsigned() {
            return;
        }
        let z = f2i(p.z * 0.0625);
        if self.vert_count_z.get() <= z.cast_unsigned() {
            return;
        }
        let mut rect = GridRect { x1: x, y1: z, x2: x, y2: z };
        let mut ctx = TBrushContext {
            center_x: p.x,
            center_y: p.z,
            start_x_bits: p.start_x.to_bits(),
            start_z_bits: p.start_z.to_bits(),
            brush_level: if p.size < 0 { self.brush_index.get() } else { p.size },
            target_altitude: p.altitude,
            ..Default::default()
        };
        if d.turn_steps == 0 {
            d.turn_angle = 0.0;
        } else if with_s_rand(|r| r.random_uint32_uniform(5)) == 0 {
            let a = d.turn_angle - d.angle_step;
            d.turn_angle = a;
            if a < 0.0 {
                d.turn_angle = a + BRUSH_TWO_PI;
            }
        } else {
            let a = d.angle_step + d.turn_angle;
            d.turn_angle = a;
            if a >= BRUSH_TWO_PI {
                d.turn_angle = a + -BRUSH_TWO_PI;
            }
        }
        if !(p.x == p.start_x && p.z == p.start_z) {
            d.stroke_angle = atan2f(p.z - p.start_z, p.x - p.start_x) + 1.570_796_3;
        }
        for c in d.components.clone() {
            ctx.desc = Some(c.clone());
            if c.texture_instance != 0 && c.texture.borrow().is_none() {
                let Some(t) = self.load_brush_texture(c.texture_instance) else { return };
                *c.texture.borrow_mut() = Some(t);
            }
            let tex = c.texture.borrow().clone();
            let angle = if c.angle_index == 0 { d.turn_angle } else { d.stroke_angle };
            let level = (ctx.brush_level as isize).cast_unsigned();
            let strength = c.lake_bed_values[level] * p.scale_a;
            ctx.strength = strength;
            let size = c.texture_values[level] * p.scale_b;
            ctx.params = *p;
            ctx.desc_angles = [d.turn_angle, d.stroke_angle];
            if c.component == 1 {
                self.init_flora_brush_info();
            } else if c.component == 2 && strength > 1.0 {
                ctx.strength = 1.0;
            }
            let water = || self.surface_water.borrow().clone().expect("cSTETerrain+0x38");
            let f: Option<BrushFn> = match c.component {
                10 => {
                    water().create_spring(self.get_vert_index(x, z));
                    None
                }
                1 => (self.flora_type_count.get() != 0).then_some(Self::brush_fn_flora as BrushFn),
                0 => Some(Self::brush_fn_raise_lower),
                2 => Some(Self::brush_fn_smoothen),
                3 => Some(Self::brush_fn_paint),
                4 => Some(Self::brush_fn_place_effect),
                5 => Some(Self::brush_fn_level),
                6 => {
                    self.apply_water_erosion_brush(&mut ctx, f2i(size * 0.0625), &mut rect);
                    None
                }
                7 => Some(Self::brush_fn_volcano_ash),
                8 => Some(Self::brush_fn_lake_bed),
                // Gets the vertex index with `get_vert_index`. Rain hands back the brush function.
                9 => {
                    let amount = ctx.strength;
                    water().rain(self.get_vert_index(x, z), &mut ctx, &mut rect, amount)
                }
                _ => None,
            };
            if let Some(f) = f {
                match &tex {
                    None => self.apply_brush_at_location(x, z, size, angle, f, 1, &mut ctx, &mut rect),
                    Some(t) => self.apply_brush_at_location_tex(t, x, z, size, angle, f, &mut ctx, &mut rect),
                }
            }
            self.do_post_brush_application_operation(c.component, &mut ctx, &mut rect);
            // Smallest rectangle covering both: the min and max of each field.
            let u = p.dirty_rect;
            p.dirty_rect =
                GridRect { x1: u.x1.min(rect.x1), y1: u.y1.min(rect.y1), x2: u.x2.max(rect.x2), y2: u.y2.max(rect.y2) };
        }
    }

    /// Resets the dirty rectangle to empty. Returns false when the brush ID is not in the brush map.
    /// Otherwise applies the brush components, then redisplays the terrain over the dirty rectangle when the redisplay flag is set and the rectangle is not empty.
    /// The brush map entry is not borrowed across the brush functions. Components work on a copy (their textures are shared `Rc`s), and the two angles are written back to the map afterwards.
    pub fn apply_brush(&self, id: u32, p: &mut av_iface::TerrainBrushParameters) -> bool {
        p.dirty_rect = GridRect { x1: K_EMPTY_RECT[0], y1: K_EMPTY_RECT[1], x2: K_EMPTY_RECT[2], y2: K_EMPTY_RECT[3] };
        let Some(mut d) = with_statics(|s| s.brush_description_map.get(&id).cloned()) else { return false };
        self.apply_brush_components(&mut d, p);
        with_statics(|s| {
            if let Some(e) = s.brush_description_map.get_mut(&id) {
                e.turn_angle = d.turn_angle;
                e.stroke_angle = d.stroke_angle;
            }
        });
        // This value is a byte (the callers write a bool there).
        let r = p.dirty_rect;
        if p.amount.trailing_zeros() >= 8 || r.x1 > r.x2 || r.y1 > r.y2 {
            return true;
        }
        self.redisplay_terrain_rect(true, true, &r, p.redisplay_flags);
        true
    }
}

/// Class ID under which a COM director may provide the 3D terrain view. The view's interface sits 0x18 into that object.
pub const CLSID_TERRAIN_VIEW3D: u32 = 0xc9b8_4e10;
pub const IID_TERRAIN_VIEW3D: u32 = 0x6771_477d;

/// Services the post-city-init step needs from globals the port has no typed slot for: the view utilities and the COM class factory. It also supplies the view's init services, as the view's creator would.
pub trait TerrainPostCityInitHost: crate::terrain_view3_d::TerrainViewInitHost {
    /// The zoom level from the view utilities, or None when there are no view utilities.
    fn view_utilities_f14(&self) -> Option<i32>;
    /// Creates the terrain view through the COM class factory, using the view's class and interface
    /// ids.
    /// Returns Some(view) when it succeeds; a null `p` stays null.
    fn gzcom_create_terrain_view(&self) -> Option<Rc<RefCell<crate::terrain_view3_d::TerrainView3D>>>;
}

impl Terrain {
    /// Runs once. Takes the zoom from the view utilities when present.
    /// If there is no view yet, creates one through the COM class factory if it provides one,
    /// otherwise directly, and takes a reference to it. Initialises the view with this terrain as
    /// its render source and the host's services. Then sets a flag and runs the weather simulator's
    /// post-city-init.
    /// Over the terrain rectangle, recalculates normals and assigns cliff textures, then assigns
    /// surface textures and colours (which may change the rectangle).
    /// Stores the view's water ripple, water wave and overlay manager as references, each
    /// reference-counted when non-null.
    /// Unlike the original game, the view's init gets this terrain as its render source, since the
    /// view reads it through that seam and the terrain does not implement it. The COM face stays as
    /// the caller set it, because the view is not a COM object here. A missing weather simulator is
    /// an `expect` failure.
    pub fn do_post_city_init(
        &self,
        render: Rc<dyn crate::terrain_view3_d::TerrainRenderTerrain>,
        host: &dyn TerrainPostCityInitHost,
    ) {
        if self.post_city_init_done.get() {
            return;
        }
        self.post_city_init_done.set(true);
        if let Some(v) = host.view_utilities_f14() {
            self.brush_index.set(v);
        }
        if self.terrain_view.borrow().is_none() {
            let view = match host.gzcom_create_terrain_view() {
                Some(v) => v,
                None => {
                    // `new TerrainView3D` and its AddRef (no count kept: Unknown's).
                    Rc::new(RefCell::new(crate::terrain_view3_d::TerrainView3D::new()))
                }
            };
            *self.terrain_view.borrow_mut() = Some(view);
        }
        let view = self.terrain_view.borrow().clone().expect("cSTETerrain+0x110");
        view.borrow_mut().init(render, host);
        self.view_initialized.set(1);
        self.weather_sim.borrow().clone().expect("cSTETerrain+0x140").do_post_city_init();
        let r = self.terrain_rect.get();
        self.calculate_normals_and_assign_cliff_textures(&r);
        let mut r = self.terrain_rect.get();
        self.assign_surface_textures_and_colors(&mut r);
        self.terrain_rect.set(r);
        let v = view.borrow();
        *self.water_ripple.borrow_mut() = v.water_ripple.clone();
        *self.water_wave.borrow_mut() = v.water_wave.clone();
        *self.overlay_manager.borrow_mut() = v.overlay_managers[0].clone();
    }
}

/// The SL services that the post-city-init step and the view's init use, as the COM face runs them.
/// Unlike the original game, the view's COM object is `TerrainView3DCom`, which wraps the
/// `terrain_view`; the class factory creates it through `TerrainView3DCom::new`.
/// Calls to add view objects made during view init run while the view is borrowed mutably, so they
/// are queued and made after init returns, in the same order. Nothing between them and the end of
/// init reaches the renderer. The surface water is the terrain's own surface water object, the same
/// one created at terrain init and handed to SL.
pub struct SlTerrainPostCityInitHost {
    /// The view's COM object: the one from the save, or the one the COM class factory creates.
    pub com: RefCell<Option<Rc<crate::terrain_view3_d::TerrainView3DCom>>>,
    pub water: Option<Rc<SurfaceWater>>,
    /// The `AddViewObject` calls of Init, in order.
    pub queued: RefCell<Vec<(crate::terrain_view3_d::TerrainInitViewObject, i32, u32)>>,
}

impl SlTerrainPostCityInitHost {
    /// The view's wrapper object (`com`), when there is one.
    fn view_com(&self) -> Option<Rc<crate::terrain_view3_d::TerrainView3DCom>> {
        self.com.borrow().clone()
    }

    /// The queued calls that add a view object to the renderer, as made by Init: each takes the
    /// object, its layer and its priority. The overlay managers go as themselves (B0020), through
    /// the class's view object base with no interface lookup. The selected terrain area goes as its
    /// view object face (zone-drag and level-terrain rectangles, picked cells). One further field
    /// is never created; Init only queues it when it exists.
    pub fn flush_renderer(&self, view: &crate::terrain_view3_d::TerrainView3D) {
        use crate::terrain_view3_d::TerrainInitViewObject as O;
        let Some(r) = ctx().try_renderer() else { return };
        let queued: Vec<_> = self.queued.borrow_mut().drain(..).collect();
        for (obj, layer, prio) in queued {
            let o: Option<Rc<dyn av_iface::ViewObject3DInterface>> = match obj {
                O::TerrainView => self.view_com().map(|c| c as Rc<dyn av_iface::ViewObject3DInterface>),
                O::WaterRipple => view.water_ripple.clone().map(|w| w as Rc<dyn av_iface::ViewObject3DInterface>),
                O::Overlay(i) => view.overlay_managers[i].clone().map(|m| m as Rc<dyn av_iface::ViewObject3DInterface>),
                O::SelectedArea => {
                    view.selected_area_view.clone().map(|a| a as Rc<dyn av_iface::ViewObject3DInterface>)
                }
                O::Fb0 => continue,
            };
            r.add_view_object(o.as_ref(), layer, prio);
        }
    }
}

impl crate::terrain_view3_d::TerrainViewInitHost for SlTerrainPostCityInitHost {
    fn preferences_display_grid(&self) -> bool {
        ctx().try_preferences().is_some_and(|p| p.bytes()[1] != 0)
    }
    fn surface_water(&self) -> Rc<dyn crate::terrain_view3_d::TerrainViewWater> {
        self.water.clone().expect("SL::spSurfaceWater")
    }
    /// The view as its terrain-view interface: the wrapper object itself.
    fn terrain_view(&self) -> Option<Rc<dyn TerrainViewInterface>> {
        self.view_com().map(|c| c as Rc<dyn TerrainViewInterface>)
    }
    fn has_ms2(&self) -> bool {
        ctx().try_ms2().is_some()
    }
    fn ms2_add_notification(&self, msg: u32) {
        let target = self.view_com().map(|c| c as Rc<dyn framework::message2::MessageTarget2Interface>);
        if let (Some(ms2), Some(t)) = (ctx().try_ms2(), target) {
            ms2.add_notification(&t, msg);
        }
    }
    fn has_renderer(&self) -> bool {
        ctx().try_renderer().is_some()
    }
    fn renderer_add_view_object(&self, obj: crate::terrain_view3_d::TerrainInitViewObject, layer: i32, priority: u32) {
        self.queued.borrow_mut().push((obj, layer, priority));
    }
}

impl TerrainPostCityInitHost for SlTerrainPostCityInitHost {
    /// Zoom level from the view utilities.
    fn view_utilities_f14(&self) -> Option<i32> {
        let vu = ctx().try_view_utilities()?;
        Some(vu.zoom())
    }
    fn gzcom_create_terrain_view(&self) -> Option<Rc<RefCell<crate::terrain_view3_d::TerrainView3D>>> {
        let com = crate::terrain_view3_d::TerrainView3DCom::new();
        framework::refcount::add_ref(&*com); // Takes a reference to the COM object obtained from the class-object lookup.
        let view = com.view.clone();
        *self.com.borrow_mut() = Some(com);
        Some(view)
    }
}

/// The terrain view reads the surface water's list of `tWaterInfo` records, each holding a depth,
/// directly, with no bounds check.
impl crate::terrain_view3_d::TerrainViewWater for SurfaceWater {
    fn water_depth(&self, vertex: i64) -> f32 {
        self.water.borrow()[vertex.wrap::<usize>()].depth
    }
}

// Terrain static initialisation and shutdown, the readers of the terrain INI file, the texture infos and the tuning exemplar, brush parameter initialisation, and the vertex/triangle predicates.

pub use self::r_o0_19d::{TerrainReadStatics, read_statics_19d, with_read_statics_19d};

mod r_o0_19d {
    use super::*;
    use std::ffi::c_void;

    use ::av_res::exemplar_cache::{PersistResourceManagerSlots, sp_rm_slots};
    use framework::ini::IniFile;
    use framework::xglobal::parse_float_english;

    /// The resource of the terrain INI file (`ReadTerrainIniFile`: `l296.f0`/`f8`).
    pub const TERRAIN_INI_KEY: PersistResourceKey =
        PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0xaa59_7172 };
    /// The tuning exemplar (`ReadTuningParameters`: `l64.f0`/`f8`).
    pub const TUNING_EXEMPLAR_KEY: PersistResourceKey =
        PersistResourceKey { type_id: 0x6534_284a, group_id: 0x88cd_66e9, instance_id: 1 };
    /// cSCResFilterFixedGroupAndTypeId(1697917002, -1983732457) of `ReadTextureInfos`.
    pub const TEXTURE_INFO_TYPE: u32 = 0x6534_284a;
    pub const TEXTURE_INFO_GROUP: u32 = 0x89c2_a517;
    /// `ReadTextureInfo`: the float at tSurfaceCoverInfo+0 (163753712) and the first of the five
    /// curves (163753715 + i).
    pub const PROP_SURFACE_COVER_F0: u32 = 0x09c2_aef0;
    pub const PROP_SURFACE_COVER_CURVE: u32 = 0x09c2_aef3;
    /// `0.017453292f` (degrees to radians) and `1.4142135f` of `ReadTerrainIniFile`.
    const DEG_TO_RAD: f32 = f32::from_bits(0x3c8e_fa35);
    const SQRT_2: f32 = f32::from_bits(0x3fb5_04f3);

    /// The statics written by these functions that [`TerrainTunables`] and [`TerrainStatics`] do not hold.
    /// The initial values ([`TerrainReadStatics::initial`]) are the initialised data bytes captured for each static. The uninitialised ones (kSeaLevel, kSedimentSpreadRateUnderSea, kTemperatureRangeFactor, kWaterProximityRangeFactor, kNumInitialErosionPasses, kNumHydraulic/WindIterationsPerInitialErosionPass, kbAutoFlattenUponCreation, sMaxTextureId, snMaxSurfaceTextureSpread, sbInited) start at zero, and no static initialiser writes any of them.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct TerrainReadStatics {
        /// sbInited
        pub sb_inited: bool,
        /// sMaxTextureId
        pub s_max_texture_id: u32,
        /// snMaxSurfaceTextureSpread[5]
        pub sn_max_surface_texture_spread: [u32; 5],
        /// `ReadTerrainIniFile`: [`MiscTerrainTunables`] `RaiseLowerAmount`, `EnableSimulation`.
        pub k_vertex_ht_raise_lower_amount: f32,
        pub sb_simulation_enabled: bool,
        /// [`WindErosion`] `NumIterationsPerUserClick`, `NumIterationsPerSimMonth`, `TalusAngle`.
        pub k_num_wind_erosion_iterations_per_user_click: i32,
        pub k_num_wind_erosion_iterations_per_sim_month: i32,
        pub k_talus_angle: f32,
        /// [Hydrology]
        pub k_num_water_erosion_iterations_per_player_click: i32,
        pub k_num_flow_steps_for_global_water_erosion: i32,
        pub k_surface_water_threshold: f32,
        pub k_rain_fall_factor: f32,
        pub k_water_source_capacity: f32,
        pub k_water_sink_capacity: f32,
        pub k_max_sediment_per_unit_water: f32,
        pub k_min_hydr_erosion_rate: f32,
        pub k_max_hydr_erosion_rate: f32,
        pub k_hydr_erosion_rate_ramp_begin: f32,
        pub k_hydr_erosion_rate_ramp_end: f32,
        pub k_hydr_deposit_rate: f32,
        pub k_sediment_spread_rate_under_sea: f32,
        pub k_hydr_deposit_rate_under_sea: f32,
        pub k_sediment_influence_on_water_color: f32,
        pub k_max_sediment_alpha: f32,
        pub k_sediment_color_r: u8,
        pub k_sediment_color_g: u8,
        pub k_sediment_color_b: u8,
        /// `ReadTuningParameters`.
        pub k_sea_level: f32,
        pub k_default_terrain_height: f32,
        pub k_temperature_range_factor: f32,
        pub k_water_proximity_range_factor: f32,
        pub k_num_initial_erosion_passes: u32,
        pub k_num_hydraulic_iterations_per_initial_erosion_pass: u32,
        pub k_num_wind_iterations_per_initial_erosion_pass: u32,
        pub k_min_water_depth_for_deep_sea_bed_texture: f32,
        pub k_max_water_depth_for_deep_sea_bed_texture: f32,
        pub k_min_sea_level: f32,
        pub k_max_sea_level: f32,
        pub k_terrain_raise_lower_amount: f32,
        pub k_max_beach_altitude: f32,
        pub kb_auto_flatten_upon_creation: bool,
        pub kb_shore_cliffs_upon_creation: bool,
        pub k_volcanic_ash_update_interval: u32,
        pub k_num_smoothing_iterations_after_water_erosion: u32,
        pub k_edge_reconcilliation_smoothing_iterations: u32,
        pub k_edge_reconcilliation_ht_difference_threshold: f32,
    }

    impl TerrainReadStatics {
        /// The statics as they are loaded at startup: initialised data for each `k*` constant, and zero for the rest.
        pub const fn initial() -> Self {
            let f = f32::from_bits;
            Self {
                sb_inited: false,                               // Starts at zero.
                s_max_texture_id: 0,                            // Starts at zero.
                sn_max_surface_texture_spread: [0; 5],          // Starts at zero.
                k_vertex_ht_raise_lower_amount: f(0x4128_0000), // Initial value: 10.5.
                sb_simulation_enabled: true,                    // Initial value: 01.
                k_num_wind_erosion_iterations_per_user_click: 5,
                k_num_wind_erosion_iterations_per_sim_month: 1,
                k_talus_angle: f(0x3f4a_3d71), // Initial value: 0.79.
                k_num_water_erosion_iterations_per_player_click: 1,
                k_num_flow_steps_for_global_water_erosion: 35,
                k_surface_water_threshold: f(0x4120_0000), // Initial value: 10.
                k_rain_fall_factor: f(0x3c23_d70a),        // Initial value: 0.01.
                k_water_source_capacity: f(0x40b0_0000),   // Initial value: 5.5.
                k_water_sink_capacity: f(0x40b0_0000),     // Initial value: 5.5.
                k_max_sediment_per_unit_water: f(0x40a0_0000), // Initial value: 5.
                k_min_hydr_erosion_rate: f(0x3ca3_d70a),   // Initial value: 0.02.
                k_max_hydr_erosion_rate: f(0x3d75_c28f),   // Initial value: 0.06.
                k_hydr_erosion_rate_ramp_begin: f(0x40a4_1893), // Initial value: 5.128.
                k_hydr_erosion_rate_ramp_end: f(0x4218_8f5c), // Initial value: 38.14.
                k_hydr_deposit_rate: f(0x3e4c_cccd),       // Initial value: 0.2.
                k_sediment_spread_rate_under_sea: 0.0,     // Starts at zero.
                k_hydr_deposit_rate_under_sea: f(0x3ca3_d70a), // Initial value: 0.02.
                k_sediment_influence_on_water_color: f(0x3dcc_cccd), // Initial value: 0.1.
                k_max_sediment_alpha: f(0x3f00_0000),      // Initial value: 0.5.
                k_sediment_color_r: 0x76,
                k_sediment_color_g: 0x71,
                k_sediment_color_b: 0x68,
                k_sea_level: 0.0,                                           // Starts at zero.
                k_default_terrain_height: f(0x4248_0000),                   // Initial value: 50.
                k_temperature_range_factor: 0.0,                            // Starts at zero.
                k_water_proximity_range_factor: 0.0,                        // Starts at zero.
                k_num_initial_erosion_passes: 0,                            // Starts at zero.
                k_num_hydraulic_iterations_per_initial_erosion_pass: 0,     // Starts at zero.
                k_num_wind_iterations_per_initial_erosion_pass: 0,          // Starts at zero.
                k_min_water_depth_for_deep_sea_bed_texture: f(0x4170_0000), // Initial value: 15.
                k_max_water_depth_for_deep_sea_bed_texture: f(0x41f0_0000), // Initial value: 30.
                k_min_sea_level: super::K_MIN_SEA_LEVEL_INIT,               // Initial value: -10.1.
                k_max_sea_level: super::K_MAX_SEA_LEVEL_INIT,               // Default maximum sea level: 200.1.
                k_terrain_raise_lower_amount: f(0x41a0_0000), // Amount by which terrain is raised or lowered per step: 20.
                k_max_beach_altitude: f(0x40e0_0000),         // Maximum beach altitude: 7.
                kb_auto_flatten_upon_creation: false,
                kb_shore_cliffs_upon_creation: true,
                k_volcanic_ash_update_interval: 10_000_000,
                k_num_smoothing_iterations_after_water_erosion: 1,
                k_edge_reconcilliation_smoothing_iterations: 5,
                k_edge_reconcilliation_ht_difference_threshold: f(0x3f99_999a), // Height-difference threshold for edge reconciliation: 1.2.
            }
        }
    }

    thread_local! {
        static READ_STATICS: Cell<TerrainReadStatics> = const { Cell::new(TerrainReadStatics::initial()) };
        /// Resource manager handle, held by a reference taken at static init and released at static shutdown.
        static RES_MAN: RefCell<Option<Rc<dyn PersistResourceManagerSlots>>> = const { RefCell::new(None) };
    }

    /// The statics of [`TerrainReadStatics`].
    pub fn read_statics_19d() -> TerrainReadStatics {
        READ_STATICS.with(std::cell::Cell::get)
    }

    /// Changes the statics of [`TerrainReadStatics`].
    pub fn with_read_statics_19d<R>(f: impl FnOnce(&mut TerrainReadStatics) -> R) -> R {
        READ_STATICS.with(|c| {
            let mut s = c.get();
            let r = f(&mut s);
            c.set(s);
            r
        })
    }

    pub(super) fn res_man() -> Option<Rc<dyn PersistResourceManagerSlots>> {
        RES_MAN.with(|r| r.borrow().clone())
    }

    /// Parses a string as an unsigned integer: base 16 if it starts with 0x or 0X, or has an A-F or a-f digit before the first non-digit; otherwise base 10. Uses libc strtoul.
    fn convert_to_uint_ptr(s: &str) -> u64 {
        let b: Vec<u8> = s.bytes().take_while(|&c| c != 0).collect();
        let mut base = 10;
        if b.first() == Some(&b'0') && b.get(1).map(|c| c | 0x20) == Some(b'x') {
            base = 16;
        } else {
            for &c in &b {
                let v = c.wrapping_add(191);
                if v <= 37 && (270_582_939_711u64 >> (v & 63)) & 1 != 0 {
                    base = 16;
                    break;
                }
                if c.wrapping_sub(48) > 9 {
                    break;
                }
            }
        }
        super::strtoul_safe(&b, base)
    }

    /// Tangent of a float, using the `x86_64` libm implementation bit for bit. The correctly rounded tanf differs by one ulp on some angles, e.g. 0x3f060a92.
    fn tanf(x: f32) -> f32 {
        framework::x86_libm::tanf(x)
    }

    /// Reads a float property from the holder into `out`. Returns whether the property was present.
    pub(super) fn prop_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut f32) -> bool {
        match h.get_property(id) {
            Some(p) => p.get_property_value().get_val_float32(out) & 0xff != 0,
            None => false,
        }
    }

    /// Reads a u32 property from the holder into `out`. Returns whether the property was present.
    pub(super) fn prop_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
        match h.get_property(id) {
            Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
            None => false,
        }
    }

    /// The unsigned overload into a static kept as i32 in [`TerrainTunables`].
    fn prop_u32_as_i32(h: &dyn PropertyHolderInterface, id: u32, out: &mut i32) -> bool {
        let mut v = (*out).cast_unsigned();
        let ok = prop_u32(h, id, &mut v);
        *out = v.cast_signed();
        ok
    }

    /// `cSCPropertyHelp::GetPropertyValue(holder`, id, unsigned char&).
    pub(super) fn prop_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
        match h.get_property(id) {
            Some(p) => p.get_property_value().get_val_uint8(out) & 0xff != 0,
            None => false,
        }
    }

    /// If the property is missing, the vector is left unchanged. Otherwise it is filled with the property's `GetCount` values, read as `RefFloat32`.
    pub(super) fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
        let Some(p) = h.get_property(id) else { return false };
        let v = p.get_property_value();
        *out = v.float32_values();
        true
    }

    /// `cSCPropertyHelp::GetPropertyValue(holder`, id, vector<unsigned>&): as the float one, by
    /// `RefUint32`.
    pub(super) fn prop_vec_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
        let Some(p) = h.get_property(id) else { return false };
        let v = p.get_property_value();
        *out = v.uint32_values();
        true
    }

    fn stat_vec_f32(h: &dyn PropertyHolderInterface, id: u32, field: fn(&mut TerrainStatics) -> &mut Vec<f32>) {
        let mut v = with_statics(|s| field(s).clone());
        prop_vec_f32(h, id, &mut v);
        with_statics(|s| *field(s) = v);
    }

    /// The exemplar `key` of `rm`, fetched from the resource manager, as its property holder.
    pub(super) fn exemplar_holder(
        rm: &dyn PersistResourceManagerSlots,
        key: &PersistResourceKey,
    ) -> Option<Rc<dyn PropertyHolderInterface>> {
        let e = rm.get_resource(key, IID_ISC_RES_EXEMPLAR)?.role::<dyn ResExemplarInterface>()?;
        Some(e.as_isc_property_holder().expect("cISCResExemplar +0x30"))
    }

    impl Terrain {
        /// Initialises the terrain statics once: registers the shutdown callback with the game service, takes a reference to the resource manager, then reads texture infos, the terrain INI file, tuning parameters and brush descriptions. Always returns true.
        pub fn static_init() -> bool {
            if read_statics_19d().sb_inited {
                return true;
            }
            with_read_statics_19d(|s| s.sb_inited = true);
            if let Some(app) = ctx().try_sc4() {
                app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
            }
            RES_MAN.with(|r| *r.borrow_mut() = sp_rm_slots());
            Self::read_texture_infos();
            Self::read_terrain_ini_file();
            Self::read_tuning_parameters();
            Self::read_brush_descriptions();
            true
        }

        /// Shuts the terrain statics down, only after init: clears the initialised flag, unregisters the shutdown callback, releases brush descriptions, then releases the resource manager. Always returns true.
        pub fn static_shutdown(_ctx: *mut c_void) -> bool {
            if !read_statics_19d().sb_inited {
                return true;
            }
            with_read_statics_19d(|s| s.sb_inited = false);
            if let Some(app) = ctx().try_sc4() {
                app.unregister_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
            }
            Self::release_brush_descriptions();
            RES_MAN.with(|r| r.borrow_mut().take());
            true
        }

        /// Does nothing without a resource manager. Otherwise resets the maximum texture id to 0, reads the texture info for each matching resource key in enumeration order, then increments the maximum id by one.
        pub fn read_texture_infos() {
            let Some(rm) = res_man() else { return };
            with_read_statics_19d(|s| s.s_max_texture_id = 0);
            let filter = ::av_res::res_filter::ResFilterFixedGroupAndTypeId::new(TEXTURE_INFO_TYPE, TEXTURE_INFO_GROUP);
            let f = |k: &PersistResourceKey| filter.is_key_included(k);
            if let Some(keys) = rm.get_available_resource_list(Some(&f)) {
                for key in &keys {
                    Self::read_texture_info(key, std::ptr::null_mut());
                }
            }
            with_read_statics_19d(|s| s.s_max_texture_id = s.s_max_texture_id.wrapping_add(1));
        }

        /// Records the largest texture id seen, creating a zeroed surface-cover entry for this instance if
        /// none exists. Then loads the exemplar and, if it loads, reads its base value and, for each indexed
        /// curve property, its points. For each curve the spread is raised to ceil(last x * 0.0625) if larger,
        /// and the last x is stored. Returns whether the exemplar loaded.
        /// Unlike the original game, with fewer than two floats the last x is 0 rather than read out of bounds.
        pub fn read_texture_info(key: &PersistResourceKey, _ctx: *mut c_void) -> bool {
            let id = key.instance_id;
            with_read_statics_19d(|s| {
                if id > s.s_max_texture_id {
                    s.s_max_texture_id = id;
                }
            });
            with_statics(|s| {
                if s.surface_cover_textures.get(&id).is_none() {
                    s.surface_cover_textures.insert(id, TSurfaceCoverInfo::default());
                }
            });
            let Some(rm) = res_man() else { return false };
            let Some(h) = exemplar_holder(&*rm, key) else { return false };
            let h = &*h;
            let mut info = with_statics(|s| s.surface_cover_textures.get(&id).cloned()).expect("inserted above");
            prop_f32(h, PROP_SURFACE_COVER_F0, &mut info.extent);
            for i in 0..5usize {
                let Some(p) = h.get_property(PROP_SURFACE_COVER_CURVE + i.trunc::<u32>()) else { continue };
                let v = p.get_property_value();
                let n = v.get_count().cast_signed();
                // A count of 2^31 or more is negative and reads nothing.
                let data: Vec<f32> = if n > 0 { v.float32_values() } else { Vec::new() };
                let last_x = if n >= 2 { data[n.wrap::<usize>() - 2] } else { 0.0 };
                let spread = f2l((last_x * 0.0625).ceil()).trunc::<u32>();
                info.spread[i] = spread;
                with_read_statics_19d(|s| {
                    if s.sn_max_surface_texture_spread[i] < spread {
                        s.sn_max_surface_texture_spread[i] = spread;
                    }
                });
                let mut pts = Vec::new();
                if n >= 2 {
                    for k in 0..((n.cast_unsigned()) >> 1) as usize {
                        pts.push(GridPoint { x: data[2 * k], y: data[2 * k + 1] });
                    }
                }
                info.curves[i].set_response_curve_data(&pts);
                info.last_x[i] = last_x;
            }
            with_statics(|s| *s.surface_cover_textures.get_mut(&id).expect("inserted above") = info);
            true
        }

        /// Loads the tuning exemplar and returns 0 if it fails. Then reads each tuning property in order; a missing one keeps its current value. Texture family membership is determined after the grid sizes are set. The sea level and default height are raised to at least the minimum terrain height. The shore cliff height-sum minimum is multiplied by 6. The first six typical brush angle increments are converted from degrees to radians in double precision. The volcanic ash update interval is the ash lifetime divided by 20. The edge curve is read from its property. Returns 0.
        /// The two bool properties share one byte, which starts at 0. If the second is missing, it keeps the first's value.
        pub fn read_tuning_parameters() -> u32 {
            let Some(rm) = sp_rm_slots() else { return 0 };
            let Some(h) = exemplar_holder(&*rm, &TUNING_EXEMPLAR_KEY) else { return 0 };
            let h = &*h;
            let mut grid = with_statics(|s| s.texture_randomization_grid_size.clone());
            prop_vec_u32(h, 0x89a3_12c2, &mut grid);
            with_statics(|s| s.texture_randomization_grid_size = grid);
            Self::determine_texture_family_members_for_grid_cells();
            let mut t = tunables();
            let mut r = read_statics_19d();
            stat_vec_f32(h, 0x48cd_7b20, |s| &mut s.max_normal_terrain_height);
            prop_f32(h, 0x48cd_7b26, &mut t.max_terrain_height);
            prop_f32(h, 0x48cd_7b27, &mut t.min_terrain_height);
            prop_f32(h, 0x48cd_7b21, &mut r.k_sea_level);
            if t.min_terrain_height > r.k_sea_level {
                r.k_sea_level = t.min_terrain_height;
            }
            prop_f32(h, 0x48cd_7b2a, &mut r.k_default_terrain_height);
            if t.min_terrain_height > r.k_default_terrain_height {
                r.k_default_terrain_height = t.min_terrain_height;
            }
            stat_vec_f32(h, 0x48cd_7b22, |s| &mut s.min_regular_ht_factor);
            stat_vec_f32(h, 0x48cd_7b23, |s| &mut s.max_regular_ht_factor);
            stat_vec_f32(h, 0x48cd_7b24, |s| &mut s.min_mountain_ht_factor);
            stat_vec_f32(h, 0x48cd_7b25, |s| &mut s.max_mountain_ht_factor);
            prop_f32(h, 0x48cd_7b28, &mut t.image_import_scale_factor);
            prop_f32(h, 0x48cd_7b30, &mut r.k_temperature_range_factor);
            prop_f32(h, 0x48cd_7b31, &mut r.k_water_proximity_range_factor);
            prop_u32(h, 0x48cd_7b40, &mut r.k_num_initial_erosion_passes);
            prop_u32(h, 0x48cd_7b41, &mut r.k_num_hydraulic_iterations_per_initial_erosion_pass);
            prop_u32(h, 0x48cd_7b42, &mut r.k_num_wind_iterations_per_initial_erosion_pass);
            stat_vec_f32(h, 0x48cd_7b43, |s| &mut s.sea_level_change_due_to_water_slider);
            prop_u32_as_i32(h, 0x48cd_7b50, &mut t.min_cells_in_useful_flat_area);
            prop_f32(h, 0x48cd_7b51, &mut t.max_ht_change_to_flatten_factor);
            prop_f32(h, 0x48cd_7b52, &mut t.max_terrace_altitude_factor);
            prop_f32(h, 0x48cd_7b53, &mut t.min_terrace_altitude_factor);
            prop_u32_as_i32(h, 0x48cd_7b54, &mut t.auto_flat_area_edge_smoothening_radius);
            prop_f32(h, 0x69ac_5640, &mut r.k_min_water_depth_for_deep_sea_bed_texture);
            prop_f32(h, 0x69ac_5641, &mut r.k_max_water_depth_for_deep_sea_bed_texture);
            prop_u32_as_i32(h, 0x48cd_7b60, &mut t.min_shore_cliff_size);
            prop_u32_as_i32(h, 0x48cd_7b64, &mut t.max_shore_cliff_size);
            prop_f32(h, 0x48cd_7b65, &mut t.max_normal_y_for_cliff);
            prop_f32(h, 0x48cd_7b61, &mut t.min_shore_cliff_candidate_ht_sum);
            t.min_shore_cliff_candidate_ht_sum *= 6.0;
            prop_f32(h, 0x48cd_7b62, &mut t.min_shore_cliff_ht);
            prop_f32(h, 0x48cd_7b63, &mut t.max_shore_cliff_ht);
            prop_f32(h, 0x48cd_7b70, &mut r.k_min_sea_level);
            prop_f32(h, 0x48cd_7b71, &mut r.k_max_sea_level);
            prop_f32(h, 0x48cd_7b72, &mut t.sea_raise_lower_amount);
            prop_f32(h, 0x48cd_7b73, &mut r.k_terrain_raise_lower_amount);
            // kMaxBeachWidth is an unsigned char in the original (the i32 here holds its byte).
            let mut beach = t.max_beach_width.trunc::<u8>();
            prop_u8(h, 0xa9c2_83d0, &mut beach);
            t.max_beach_width = i32::from(beach);
            prop_f32(h, 0xa9c2_83d1, &mut r.k_max_beach_altitude);
            let mut b = 0u8;
            prop_u8(h, 0x48cd_7b80, &mut b);
            r.kb_auto_flatten_upon_creation = b != 0;
            prop_u8(h, 0x48cd_7b81, &mut b);
            r.kb_shore_cliffs_upon_creation = b != 0;
            stat_vec_f32(h, 0x48cd_7ba0, |s| &mut s.typical_brush_angle_increment);
            // Unlike the original game, this stops at the end of a shorter vector instead of
            // writing five floats past it.
            with_statics(|s| {
                for a in s.typical_brush_angle_increment.iter_mut().take(5) {
                    *a = (f64::from(*a) * 0.017_453_293_005_625_408).to_f32_lossy();
                }
            });
            prop_u32(h, 0x8986_1864, &mut t.volcanic_ash_life_time);
            r.k_volcanic_ash_update_interval = t.volcanic_ash_life_time / 20;
            let mut steps = with_statics(|s| s.num_flow_steps_per_water_erosion_brush_application.clone());
            prop_vec_u32(h, 0x48cd_7bf1, &mut steps);
            with_statics(|s| s.num_flow_steps_per_water_erosion_brush_application = steps);
            prop_u32(h, 0x48cd_7bf3, &mut r.k_num_smoothing_iterations_after_water_erosion);
            if let Some(p) = h.get_property(0x48cd_7c00) {
                with_statics(|s| {
                    s.edge_reconcilliation_smoothing_radius_vs_height_diff
                        .set_response_curve_data_from_property(Some(&*p))
                });
            }
            prop_u32(h, 0x48cd_7c01, &mut r.k_edge_reconcilliation_smoothing_iterations);
            prop_f32(h, 0x48cd_7c02, &mut r.k_edge_reconcilliation_ht_difference_threshold);
            set_tunables(t);
            with_read_statics_19d(|s| *s = r);
            0
        }

        /// Reads the terrain INI resource. Returns 0 if there is no such file. Otherwise parses it as an INI and applies it, releases the file, and returns 0.
        pub fn read_terrain_ini_file() -> u32 {
            let Some(file) = ::av_lib::utility::get_resource_file(&TERRAIN_INI_KEY, false) else {
                return 0;
            };
            // Builds the INI reader over the file. The file is released when the reader is dropped.
            let ini = IniFile::from_gz_file(&file);
            Self::read_terrain_ini_file_with(&ini);
            0
        }

        /// Applies the INI settings to the open file. First it enumerates the texture map table section for the first terrain type and adds each temperature and moisture surface-cover entry, then reads the misc textures for terrain types. Then it reads each setting key in order. Floats are parsed as English-format doubles and stored as f32. Integers are parsed with the unsigned pointer-width conversion and truncated to the field's type.
        /// Talus angle (degrees) keeps its current value when missing. In either case the cross height-difference threshold is tan(angle) * 16, and the diagonal threshold is that times 1.4142135. The erosion ramps are tan(degrees * 0.017453292) * 16. Sediment spread rate under the sea and max sediment alpha are capped at 1.
        pub fn read_terrain_ini_file_with(ini: &IniFile) {
            const MISC: &str = "MiscTerrainTunables";
            const WIND: &str = "WindErosion";
            const HYDRO: &str = "Hydrology";
            ini.enum_entries(&format!("{}TextureMapTable", K_TERRAIN_TYPE_NAMES[0]), |k, v| {
                Self::add_temperature_and_moisture_to_surface_cover_entry(k, v, 0);
            });
            Self::read_misc_textures_for_terrain_types(ini);
            let rd = |s: &str, k: &str| ini.read_entry(s, k).map(str::to_owned);
            let atof = |v: &str| parse_float_english(v.as_bytes()).to_f32_lossy();
            let mut t = tunables();
            let mut r = read_statics_19d();
            if let Some(v) = rd(MISC, "RaiseLowerAmount") {
                r.k_vertex_ht_raise_lower_amount = atof(&v);
            }
            if let Some(v) = rd(MISC, "EnableSimulation") {
                r.sb_simulation_enabled = convert_to_uint_ptr(&v) != 0;
            }
            if let Some(v) = rd(WIND, "NumIterationsPerUserClick") {
                r.k_num_wind_erosion_iterations_per_user_click = convert_to_uint_ptr(&v).trunc::<i32>();
            }
            if let Some(v) = rd(WIND, "NumIterationsPerSimMonth") {
                r.k_num_wind_erosion_iterations_per_sim_month = convert_to_uint_ptr(&v).trunc::<i32>();
            }
            let talus = match rd(WIND, "TalusAngle") {
                None => r.k_talus_angle,
                Some(v) => {
                    let a = convert_to_uint_ptr(&v).to_f32_lossy() * DEG_TO_RAD;
                    r.k_talus_angle = a;
                    a
                }
            };
            let cross = tanf(talus) * 16.0;
            t.cross_ht_diff_threshold = cross;
            t.diagonal_ht_diff_threshold = cross * SQRT_2;
            if let Some(v) = rd(WIND, "ErosionFactor") {
                t.wind_erosion_factor = atof(&v);
            }
            if let Some(v) = rd(HYDRO, "NumWaterErosionIterationsPerPlayerClick") {
                r.k_num_water_erosion_iterations_per_player_click = convert_to_uint_ptr(&v).trunc::<i32>();
            }
            if let Some(v) = rd(HYDRO, "NumFlowStepsForGlobalWaterErosion") {
                r.k_num_flow_steps_for_global_water_erosion = convert_to_uint_ptr(&v).trunc::<i32>();
            }
            for (key, out) in [
                ("SurfaceWaterThreshold", &mut r.k_surface_water_threshold),
                ("RainFallFactor", &mut r.k_rain_fall_factor),
                ("WaterSourceCapacity", &mut r.k_water_source_capacity),
                ("WaterSinkCapacity", &mut r.k_water_sink_capacity),
                ("MaxSedimentPerUnitWater", &mut r.k_max_sediment_per_unit_water),
                ("MinErosionRate", &mut r.k_min_hydr_erosion_rate),
                ("MaxErosionRate", &mut r.k_max_hydr_erosion_rate),
            ] {
                if let Some(v) = rd(HYDRO, key) {
                    *out = atof(&v);
                }
            }
            if let Some(v) = rd(HYDRO, "HydrErosionRateRampBegin") {
                r.k_hydr_erosion_rate_ramp_begin = tanf(atof(&v) * DEG_TO_RAD) * 16.0;
            }
            if let Some(v) = rd(HYDRO, "HydrErosionRateRampEnd") {
                r.k_hydr_erosion_rate_ramp_end = tanf(atof(&v) * DEG_TO_RAD) * 16.0;
            }
            if let Some(v) = rd(HYDRO, "DepositRate") {
                r.k_hydr_deposit_rate = atof(&v);
            }
            if let Some(v) = rd(HYDRO, "SedimentSpreadRateUnderSea") {
                r.k_sediment_spread_rate_under_sea = atof(&v);
            }
            if r.k_sediment_spread_rate_under_sea > 1.0 {
                r.k_sediment_spread_rate_under_sea = 1.0;
            }
            if let Some(v) = rd(HYDRO, "DepositRateUnderSea") {
                r.k_hydr_deposit_rate_under_sea = atof(&v);
            }
            if let Some(v) = rd(HYDRO, "SedimentInfluenceOnWaterColor") {
                r.k_sediment_influence_on_water_color = atof(&v);
            }
            if let Some(v) = rd(HYDRO, "MaxSedimentAlpha") {
                r.k_max_sediment_alpha = atof(&v);
            }
            if r.k_max_sediment_alpha > 1.0 {
                r.k_max_sediment_alpha = 1.0;
            }
            if let Some(v) = rd(HYDRO, "SedimentColorRed") {
                r.k_sediment_color_r = convert_to_uint_ptr(&v).trunc::<u8>();
            }
            if let Some(v) = rd(HYDRO, "SedimentColorGreen") {
                r.k_sediment_color_g = convert_to_uint_ptr(&v).trunc::<u8>();
            }
            if let Some(v) = rd(HYDRO, "SedimentColorBlue") {
                r.k_sediment_color_b = convert_to_uint_ptr(&v).trunc::<u8>();
            }
            set_tunables(t);
            with_read_statics_19d(|s| *s = r);
        }

        /// Fills the eight brush-parameter floats in order, with eight sequential uniform random draws in the range 0 to 2pi.
        pub fn init_brush_parameters(&self) {
            with_s_rand(|r| self.init_brush_parameters_with(r));
        }

        /// Initialises the brush parameters using the given random generator.
        pub fn init_brush_parameters_with(&self, rand: &mut Random) {
            let mut p = [0f32; 8];
            for a in &mut p {
                *a = rand.random_double_range_uniform(0.0, 6.283_185_482_025_146_5).to_f32_lossy();
            }
            self.brush_params.set(p);
        }

        /// The vertex index `z * 0x50 + x` (32-bit product, then `movslq`).
        fn vert_index_19d(&self, x: u32, z: u32) -> usize {
            i64::from(z.wrapping_mul(self.vert_count_x.get()).wrapping_add(x).cast_signed()).wrap::<usize>()
        }

        /// The cell bounds of the triangle predicates (unsigned).
        fn cell_in_bounds_19d(&self, x: u32, z: u32) -> bool {
            (self.cell_count_x.get().cast_unsigned()) > x && (self.cell_count_z.get().cast_unsigned()) > z
        }

        /// The vertex bounds.
        fn vert_in_bounds_19d(&self, x: u32, z: u32) -> bool {
            self.vert_count_x.get() > x && self.vert_count_z.get() > z
        }

        /// Returns false outside the cell grid. Otherwise checks flag bit 0x20 of the vertex's flags.
        pub fn is_even_triangle_hidden(&self, x: u32, z: u32) -> bool {
            self.cell_in_bounds_19d(x, z) && self.vertices.borrow()[self.vert_index_19d(x, z)].flags & 0x20 != 0
        }

        /// Returns false outside the cell grid. Otherwise checks flag bit 0x40 of the vertex's flags.
        pub fn is_odd_triangle_hidden(&self, x: u32, z: u32) -> bool {
            self.cell_in_bounds_19d(x, z) && self.vertices.borrow()[self.vert_index_19d(x, z)].flags & 0x40 != 0
        }

        /// Returns false outside the cell grid. Otherwise checks the cell's flag bits 0x30. This is also true for cells a registered chunk-diagonal provider draws along the other diagonal (`cell_diagonal`), so per-cell overlays (zone grid, network preview, marked cells, selection) follow the drawn surface. Only views read this. Altitude and point-hidden queries keep the fixed split.
        pub fn is_triangulation_flipped(&self, x: u32, z: u32) -> bool {
            if !self.cell_in_bounds_19d(x, z) {
                return false;
            }
            let verts = self.vertices.borrow();
            let base_idx = self.vert_index_19d(x, z);
            let flags = verts[base_idx].flags;
            if (flags >> 8) & 0x30 != 0 {
                return true;
            }
            crate::cell_diagonal::cell_flip(x, z, flags)
        }

        /// Whether the vertex at index `i` is land: its surface-water depth is 0 or less.
        pub fn is_land_vertex_by_index(&self, i: i32) -> bool {
            self.water().water.borrow()[i64::from(i).wrap::<usize>()].depth <= 0.0
        }

        /// Returns false outside the vertex grid. Otherwise returns true when the surface-water depth is 0 or less.
        pub fn is_land_vertex_at(&self, x: u32, z: u32) -> bool {
            self.vert_in_bounds_19d(x, z) && self.water().water.borrow()[self.vert_index_19d(x, z)].depth <= 0.0
        }

        /// Returns false outside the vertex grid. Otherwise returns true when the sea level is above the vertex altitude.
        pub fn is_sea_vertex_at(&self, x: u32, z: u32) -> bool {
            self.vert_in_bounds_19d(x, z)
                && self.sea_level.get() > self.vertices.borrow()[self.vert_index_19d(x, z)].altitude
        }
    }
}

// Vertex and cell queries, altitude setters, COM, persistence (write, read, save, load and edge altitudes), and edge reconciliation with neighbouring cities.

use ::av_lib::load_save::{AutoLoadStream, AutoSaveStream};
use ::av_lib::load_save_help_extra::{close_save_game, open_save_game};
use framework::cast::*;
use framework::libcxx::UnorderedSet;
use framework::string::EngineString;

/// The terrain's misc data record (Save/LoadMiscTerrainData): type 0x8a91e7e3, group 0xe98f9525,
/// instance 3. Altitudes: type 0xa9dd6ff4, instance 1 (the edges: instance 100 + edge). Vertex
/// properties: type 0x8a91e7e0, instance 2.
pub const TERRAIN_RECORD_GROUP: u32 = 0xe98f_9525;
pub const TERRAIN_MISC_TYPE: u32 = 0x8a91_e7e3;
pub const TERRAIN_ALTITUDES_TYPE: u32 = 0xa9dd_6ff4;
pub const TERRAIN_VERTEX_PROPERTIES_TYPE: u32 = 0x8a91_e7e0;
/// The IID Read passes to `ReadSerializable` for the terrain view (0xc9b84e10).
pub const IID_TERRAIN_VIEW_SERIAL: u32 = 0xc9b8_4e10;
/// The message `ReconcileEdgesWithNeighboringCities` posts (-899427049).
pub const MSG_EDGES_RECONCILED: u32 = <msg::TerrainEdgesReconciled as MessageId>::ID;
/// The message `SetWaterSurfaceDisplayState` sends (1790539669).
pub const MSG_WATER_SURFACE_DISPLAY_STATE: u32 = <msg::WaterSurfaceDisplay as MessageId>::ID;

/// Step in x for each of the four edges when computing vertices to reconcile: 0 west, 1 north, 2 east, 3 south.
pub const K_EDGE_X_INCREMENT: [i32; 4] = [0, 1, 0, 1];
pub const K_EDGE_Z_INCREMENT: [i32; 4] = [1, 0, 1, 0];

thread_local! {
    /// Flag controlling whether plumbing info is displayed.
    static DISPLAY_PLUMBING_INFO: Cell<bool> = const { Cell::new(false) };
}

/// Written by `SetPlumbingInfoDisplayState`.
pub fn sb_display_plumbing_info() -> bool {
    DISPLAY_PLUMBING_INFO.with(std::cell::Cell::get)
}

/// Adds land type `ty` at amount `x` to one vertex's land slots. Kept separate so a loop over the vertices can call it.
fn add_land_type(s: &mut [[u16; 2]; 3], ty: u16, x: f32) {
    let r = f2i(x * 255.0 + 1.0).trunc::<u16>();
    for slot in s.iter_mut() {
        if slot[0] == 0 {
            *slot = [ty, r];
            return;
        }
        if slot[0] == ty {
            if r <= slot[1] {
                return;
            }
            slot[1] = r;
            return;
        }
    }
    let mut min = s[0][1];
    let mut at = 0;
    // The scan starts at the second slot; the first one seeds `min`.
    #[allow(clippy::needless_range_loop, reason = "the scan starts at slot 1 and k is stored as the slot index")]
    for k in 1..3 {
        if s[k][1] < min {
            min = s[k][1];
            at = k;
        }
    }
    if min >= r {
        return;
    }
    s[at] = [ty, r];
}

/// Evaluates the response curve at `input` by delegating to the av_lib response curve with the curve's points, as the police simulator does.
fn response_curve_output(curve: &ResponseCurve, input: f32) -> f32 {
    built_response_curve(curve).get_output_value(input)
}

/// The av_lib curve [`response_curve_output`] evaluates, built once so a loop can evaluate it
/// many times (`GetOutputValue` only reads it: the same outputs as building it per call).
fn built_response_curve(curve: &ResponseCurve) -> ::av_lib::response_curve::ResponseCurve {
    use ::av_lib::response_curve as rc;
    let pts: Vec<rc::CurveControlPoint> = curve.data.iter().map(|d| rc::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut c = rc::ResponseCurve::new();
    c.set_data(&pts);
    c
}

/// Per-zoom inputs read from a surface-cover entry for the cover decision: spread, last x, extent and the curve. Gathered once per call (see [`Terrain::decide_surface_cover`]).
struct SurfaceCoverPrep {
    spread: i32,
    last_x: f32,
    /// The spread weight at each whole squared distance below `last_x`^2 / 256 (the only ones
    /// the vertex loop meets: its distances are sums of squared integers), from
    /// [`surface_cover_weight`].
    weights: Vec<f32>,
    extent: f32,
    curve: ::av_lib::response_curve::ResponseCurve,
}

impl SurfaceCoverPrep {
    fn new(info: &TSurfaceCoverInfo, fdc: usize) -> Self {
        let curve = built_response_curve(&info.curves[fdc]);
        let last_x = info.last_x[fdc];
        let max_d2 = last_x * last_x * 0.00390625;
        let n = if max_d2 > 0.0 && max_d2 < 65536.0 { max_d2.ceil().trunc_sat::<usize>() + 1 } else { 0 };
        let weights = (0..n).map(|k| surface_cover_weight(&curve, info.extent, k.to_f32_lossy())).collect();
        Self { spread: info.spread[fdc].cast_signed(), last_x, weights, extent: info.extent, curve }
    }

    /// [`surface_cover_weight`] at `d2`, from the table when `d2` is one of its whole distances.
    fn weight(&self, d2: f32) -> f32 {
        if d2 >= 0.0 && d2.fract() == 0.0 && (d2.trunc_sat::<usize>()) < self.weights.len() {
            self.weights[d2.trunc_sat::<usize>()]
        } else {
            surface_cover_weight(&self.curve, self.extent, d2)
        }
    }
}

/// Weight at squared distance `d2`. The distance comes from two Newton steps on 1/sqrt, with zero below 1e-5. It is multiplied by 16, passed through the curve, then multiplied by the extent.
fn surface_cover_weight(curve: &::av_lib::response_curve::ResponseCurve, extent: f32, d2: f32) -> f32 {
    let d = if 1e-5f32 > d2.abs() {
        0.0
    } else {
        let y = 1.0 / d2.sqrt();
        let y2 = (3.0 - y * y * d2) * y * 0.5;
        (3.0 - y2 * y2 * d2) * d2 * y2 * 0.5
    };
    curve.get_output_value(d * 16.0) * extent
}

/// Per `DecideSurfaceCover` call: the prepared entry of each cover id (`None` = not in
/// sSurfaceCoverTextures) and the binding texture count of each id at the call's zoom.
#[derive(Default)]
struct SurfaceCoverCache {
    entries: std::collections::HashMap<u32, Option<std::rc::Rc<SurfaceCoverPrep>>>,
    binding_counts: std::collections::HashMap<usize, u32>,
}

/// The fewest source vertices a surface cover pass must visit before it is split into row bands across the job
/// pool; a smaller pass (a brush stroke, a volcanic ash region) runs on the calling thread.
pub const PARALLEL_COVER_MIN_VERTICES: usize = 16_384;

/// The largest splat spread a surface cover entry may have for its pass to be split into bands (the bands read the
/// rows that far around them); a pass with a wider entry runs on the calling thread.
const MAX_BAND_HALO: i32 = 4096;

/// The thread count a surface cover pass over `sources` source vertices runs with: every worker of the job pool for
/// a large pass, the calling thread alone for a small one and for every pass of a deterministic run. Splitting a
/// pass allocates on the calling thread, the game thread, whose allocation order the test kernel fixes.
fn cover_threads(sources: usize) -> usize {
    if sources < PARALLEL_COVER_MIN_VERTICES || framework::clock::deterministic() {
        1
    } else {
        framework::threads::count()
    }
}

/// How `decide_surface_cover` splits its vertex loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoverSplit {
    /// By size and mode ([`cover_threads`]).
    Auto,
    /// The loop on the calling thread.
    #[cfg_attr(not(test), expect(dead_code, reason = "only the parity tests force the plain loop"))]
    Sequential,
    /// That many row bands ([`Terrain::decide_surface_cover_in_bands`]).
    #[cfg_attr(not(test), expect(dead_code, reason = "only the parity tests force a band count"))]
    Bands(usize),
}

/// The values `decide_surface_cover` derives once per pass and every vertex reads.
#[derive(Clone, Copy, Debug)]
struct CoverParams {
    /// The rectangle being textured: splats land only inside it.
    r: GridRect<i32>,
    /// The source vertices: the rectangle widened by the zoom's largest spread, clipped to the terrain.
    x1: i32,
    x2: i32,
    z1: i32,
    z2: i32,
    cx: i32,
    cz: i32,
    /// Vertices per row.
    w: u32,
    /// The zoom.
    fdc: usize,
    /// The zoom's largest spread (what widened the source rectangle).
    spread: i32,
    beach_alt: f32,
    temp_range: f32,
    sea_level: f32,
    max_deep: f32,
    min_deep: f32,
    low_cliff: u32,
    beach_id: i64,
    mbw: u8,
    map_base: usize,
}

/// Which branch of the cover decision a source vertex takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoverKind {
    /// Deeper than the deep sea bed texture's limit: nothing.
    Deep,
    /// A cliff vertex: the low cliff texture on itself only.
    Cliff,
    /// Under water: the sea bed textures.
    Water,
    /// Dry and close enough to the water: the beach texture.
    Beach,
    /// Dry: the texture of the surface cover map for its temperature and moisture.
    Land,
}

/// The branch of the cover decision for a source vertex of water `depth`, `flags`, water proximity `bw` and
/// altitude `alt`, in the order the vertex loop tests them.
fn cover_kind(p: &CoverParams, depth: f32, flags: u16, bw: u8, alt: f32) -> CoverKind {
    if depth > p.max_deep {
        CoverKind::Deep
    } else if flags & 8 != 0 {
        CoverKind::Cliff
    } else if depth > 0.0 {
        CoverKind::Water
    } else if bw <= p.mbw && p.beach_alt >= alt {
        CoverKind::Beach
    } else {
        CoverKind::Land
    }
}

/// A surface cover entry for the bands: its record and, prepared by the first band that meets it, its spread
/// weights (a pure function of the record, so whichever band prepares it, the values are the same).
struct CoverEntry {
    info: TSurfaceCoverInfo,
    prep: std::sync::OnceLock<SurfaceCoverPrep>,
}

/// What the cover decision reads from the statics (thread-locals of the game thread), copied once per banded pass.
struct CoverTables {
    grid_size: u32,
    grid_cells_x: i32,
    family: Vec<u16>,
    /// The binding's texture count of each id at the pass's zoom; `None` for a null binding.
    binding_counts: Vec<Option<u32>>,
    cover_map: Vec<u32>,
    entries: std::collections::HashMap<u32, CoverEntry>,
    /// The largest spread of any entry at the pass's zoom: how far a source's splat reaches.
    halo: i32,
}

impl CoverTables {
    /// The tables at zoom `fdc`; `None` when one is missing or an entry's spread is out of range.
    fn capture(fdc: usize) -> Option<CoverTables> {
        if fdc >= 5 {
            return None;
        }
        let (grid_size, family, entries, halo) = with_statics(|s| {
            let grid_size = *s.texture_randomization_grid_size.get(fdc)?;
            let mut halo = 0;
            let mut entries = std::collections::HashMap::with_capacity(s.surface_cover_textures.len());
            for (&key, info) in &s.surface_cover_textures {
                let spread = i32::try_from(info.spread[fdc]).ok().filter(|&s| s <= MAX_BAND_HALO)?;
                halo = halo.max(spread);
                entries.insert(key, CoverEntry { info: info.clone(), prep: std::sync::OnceLock::new() });
            }
            Some((grid_size, s.texture_family_member_for_grid[fdc].clone(), entries, halo))
        })?;
        let binding_counts = crate::terrain_view3_d::with_view_statics(|s| {
            s.terrain_texture_binding[fdc]
                .iter()
                .map(|b| b.as_ref().map(|b| b.textures().len().trunc::<u32>()))
                .collect()
        });
        Some(CoverTables {
            grid_size,
            grid_cells_x: texture_grid_cell_count_x()[fdc],
            family,
            binding_counts,
            cover_map: with_surface_cover_map(|m| m.to_vec()),
            entries,
            halo,
        })
    }

    /// The prepared entry of cover id `key`, `None` when the id has no entry.
    fn prep(&self, key: u32, fdc: usize) -> Option<&SurfaceCoverPrep> {
        self.entries.get(&key).map(|e| e.prep.get_or_init(|| SurfaceCoverPrep::new(&e.info, fdc)))
    }
}

/// The read-only inputs of the banded cover pass ([`Terrain::decide_surface_cover_in_bands`]), shared by the bands.
struct CoverBandInputs<'a> {
    p: CoverParams,
    tables: &'a CoverTables,
    water: &'a [TWaterInfo],
    proximity: &'a [Vec<u8>],
    /// Each vertex's altitude and flags.
    alt_flags: &'a [(f32, u16)],
    /// The moisture type of each source vertex that reads it (row-major over the source rectangle).
    moisture: &'a [i32],
    /// Source vertices per row.
    width: usize,
}

impl CoverBandInputs<'_> {
    /// One band: the destination rows `rows`, whose vertices are `verts`. Every source vertex whose splat can reach
    /// those rows, in the vertex loop's order.
    fn band(&self, rows: std::ops::Range<usize>, verts: &mut [TVertex]) {
        let p = &self.p;
        let halo = self.tables.halo.wrap::<usize>();
        let first = rows.start.saturating_sub(halo).max(p.z1.wrap::<usize>());
        let last = (rows.end - 1 + halo).min(p.z2.wrap::<usize>());
        for z in first..=last {
            for x in p.x1.wrap::<usize>()..=p.x2.wrap::<usize>() {
                self.vertex(x, z, &rows, verts);
            }
        }
    }

    /// The family member of vertex `idx` for cover id `id`, shifted into the texture's high bits
    /// ([`Terrain::surface_family_member_cached`]).
    fn family_member(&self, idx: u32, id: i64) -> u32 {
        let t = self.tables;
        let (q, rm) = (idx / self.p.w, idx % self.p.w);
        let g = t.grid_size;
        let cell = t.grid_cells_x.wrapping_mul((q / g).cast_signed()).wrapping_add((rm / g).cast_signed());
        let fam = u32::from(t.family[i64::from(cell).wrap::<usize>()]);
        let count =
            t.binding_counts[id.wrap::<usize>()].expect("sTerrainTextureBinding[zoom][id] (null in the original too)");
        (fam % count) << 12
    }

    /// The vertex loop's body for source vertex (`x`, `z`) ([`Terrain::decide_vertex_cover`]), keeping only the
    /// additions that land in the band's rows `rows` (the vertices `verts`).
    fn vertex(&self, x: usize, z: usize, rows: &std::ops::Range<usize>, verts: &mut [TVertex]) {
        let p = &self.p;
        let w = p.w as usize;
        let base = w * rows.start;
        let idx = w * z + x;
        let own = rows.contains(&z);
        let depth = self.water[idx].depth;
        let (alt, flags) = self.alt_flags[idx];
        let (xi, zi) = (x.trunc::<i32>(), z.trunc::<i32>());
        let (id, tex, on_water, on_land) = match cover_kind(p, depth, flags, self.proximity[z][x], alt) {
            CoverKind::Deep => return,
            CoverKind::Cliff => {
                if own {
                    add_land_type(&mut verts[idx - base].land, p.low_cliff.trunc::<u16>(), 50.0);
                }
                return;
            }
            CoverKind::Water => {
                let id = 19 + i64::from(depth < p.min_deep);
                (id, self.family_member(idx.trunc::<u32>(), id) | id.trunc::<u32>(), true, false)
            }
            CoverKind::Beach => {
                let id = p.beach_id;
                let tex = self.family_member(idx.trunc::<u32>(), id).wrapping_add(id.trunc::<u32>());
                let r = &p.r;
                if own && xi >= r.x1 && zi >= r.y1 && xi <= r.x2 && zi <= r.y2 {
                    add_land_type(&mut verts[idx - base].land, tex.trunc::<u16>(), 1.0);
                }
                (id, tex, true, true)
            }
            CoverKind::Land => {
                let row = if p.beach_alt >= alt {
                    31
                } else {
                    let t = (alt - p.sea_level) / p.temp_range * 30.0;
                    let c = lerp_cell(t).cast_signed();
                    let row = 31i32.wrapping_sub(c);
                    if row < 0 {
                        0
                    } else if c < 0 {
                        31
                    } else {
                        row
                    }
                };
                let col = self.moisture[(z - p.z1.wrap::<usize>()) * self.width + (x - p.x1.wrap::<usize>())];
                let k = i64::from((row << 4).wrapping_add(col));
                let id = i64::from(self.tables.cover_map[(p.map_base.wrap::<i64>() + k).wrap::<usize>()].cast_signed());
                (id, self.family_member(idx.trunc::<u32>(), id).wrapping_add(id.trunc::<u32>()), false, true)
            }
        };
        let Some(info) = self.tables.prep(id.trunc::<u32>(), p.fdc) else { return };
        let (cx, cz) = (p.cx, p.cz);
        let rad = info.spread;
        let x2 = rad.wrapping_add(xi);
        let z2 = rad.wrapping_add(zi);
        let sq = GridRect {
            x1: xi.wrapping_sub(rad).max(0),
            y1: zi.wrapping_sub(rad).max(0),
            x2: if x2.cast_unsigned() > cx.cast_unsigned() { cx } else { x2 },
            y2: if z2.cast_unsigned() > cz.cast_unsigned() { cz } else { z2 },
        };
        let mut l = GridRect::default();
        if !l.intersect_rect(&sq, &p.r) || l.y1 > l.y2 {
            return;
        }
        let (band_first, band_end) = (rows.start.trunc::<i32>(), rows.end.trunc::<i32>());
        if l.y2 < band_first || l.y1 >= band_end {
            return;
        }
        let last = info.last_x;
        let max_d2 = last * last * 0.00390625;
        let dx = l.x1.wrapping_sub(xi);
        let dz = l.y1.wrapping_sub(zi);
        let col_inc0 = dx.to_f32_lossy() + dx.to_f32_lossy() + 1.0;
        let mut row_inc = (f64::from(dz.to_f32_lossy()) * 2.0 + 1.0).to_f32_lossy();
        let mut row_d2 = dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz)).to_f32_lossy();
        let wi = p.w.cast_signed();
        let mut row_idx = wi.wrapping_mul(l.y1).wrapping_add(l.x1);
        let mut zz = l.y1;
        // The rows of the splat in the loop's order; the squared distances step through every row, and only the
        // band's rows are drawn.
        while zz < band_end {
            if l.x1 <= l.x2 && zz >= band_first {
                let mut d2 = row_d2;
                let mut inc = col_inc0;
                let mut vi = row_idx.wrap::<usize>();
                let mut xx = l.x1;
                loop {
                    let dry = 0.0 >= self.water[vi].depth;
                    if (dry || on_water) && (!dry || on_land) {
                        let vertex = &mut verts[vi - base];
                        let go = if p.beach_alt >= vertex.altitude {
                            let wide = self.proximity[zz.wrap::<usize>()][xx.wrap::<usize>()] > p.mbw;
                            max_d2 > d2 && (wide || !dry)
                        } else {
                            max_d2 > d2
                        };
                        if go {
                            let v = info.weight(d2);
                            if v > 0.0 {
                                add_land_type(&mut vertex.land, tex.trunc::<u16>(), v);
                            }
                        }
                    }
                    vi += 1;
                    d2 += inc;
                    inc += 2.0;
                    xx = xx.wrapping_add(1);
                    if xx > l.x2 {
                        break;
                    }
                }
            }
            if zz >= l.y2 {
                break;
            }
            row_d2 += row_inc;
            row_inc += 2.0;
            row_idx = row_idx.wrapping_add(wi);
            zz += 1;
        }
    }
}

/// The value `std::map`<int, `float>::operator`[] gives, raised to `v` when absent or smaller: the
/// inlined `lower_bound` + `if (v > it->second)` of `ComputeMaxHeightsForEdgeVertices` and
/// `UpdateMaxHeightsForEdgeVerticesAssumingDefaultNeighborHt`.
fn map_raise(map: &mut BTreeMap<i32, f32>, key: i32, v: f32) {
    match map.get_mut(&key) {
        Some(e) => {
            if v > *e {
                *e = v;
            }
        }
        None => {
            map.insert(key, v);
        }
    }
}

const fn empty_rect() -> GridRect<i32> {
    GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN }
}

/// The segment behind an `OStream`: it is cast to a DB segment output stream, then
/// `get_segment` is called on it, and the result is cast to a persist DB segment;
/// null when a step is null.
fn o_stream_segment(s: &dyn OStream) -> Option<Rc<dyn PersistDBSegment>> {
    s.as_db_segment_o_stream().and_then(|os| os.get_segment()).and_then(|sg| sg.as_igz_persist_db_segment())
}

/// The same for an IStream (DBSegmentIStreamInterface, 0x4999a8f5).
fn i_stream_segment(s: &dyn IStream) -> Option<Rc<dyn PersistDBSegment>> {
    s.as_db_segment_i_stream().and_then(|is| is.get_segment()).and_then(|sg| sg.as_igz_persist_db_segment())
}

impl Terrain {
    // ---- triviais -------------------------------------------------------------------------

    /// Returns the initialised flag.
    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }

    /// Width of one terrain cell: `16.0`.
    pub fn cell_width(&self) -> f32 {
        16.0
    }

    /// Number of cells along X, from the stored terrain dimensions.
    pub fn cell_count_x(&self) -> u32 {
        self.cell_count_x.get().cast_unsigned()
    }

    /// Number of cells along Z, from the stored terrain dimensions.
    pub fn cell_count_z(&self) -> u32 {
        self.cell_count_z.get().cast_unsigned()
    }

    /// Minimum altitude of the terrain, from the stored height range.
    pub fn min_height(&self) -> f32 {
        self.min_height.get()
    }

    /// Maximum altitude of the terrain, from the stored height range.
    pub fn max_height(&self) -> f32 {
        self.max_height.get()
    }

    /// Lowest altitude a terrain vertex may take: `5.0` by default, replaced by the value from the terrain tuning data when it is loaded.
    pub fn min_allowed_height(&self) -> f32 {
        tunables().min_terrain_height
    }

    /// Highest altitude a terrain vertex may take: `200.0` by default, replaced by the value from the terrain tuning data when it is loaded.
    /// Returning only the constant broke city placement: `SmoothenNetwork`'s height range (0, max + 20) excluded every vertex of a city above 220 m, so `PlaceNetwork` failed with error 0xf0000006.
    pub fn max_allowed_height(&self) -> f32 {
        tunables().max_terrain_height
    }

    /// Terrain type stored for this terrain.
    pub fn terrain_type(&self) -> i32 {
        self.terrain_type.get()
    }

    /// Default amount by which terrain is raised or lowered: `20.0` by default, replaced by the value from the terrain tuning data when it is loaded.
    pub fn get_default_terrain_raise_lower_amount(&self) -> f32 {
        read_statics_19d().k_terrain_raise_lower_amount
    }

    /// Number of water vertices, from the stored terrain data.
    pub fn number_of_water_vertices(&self) -> i32 {
        self.number_of_water_vertices_f108.get()
    }

    /// Whether texture updates are currently being accumulated.
    pub fn is_accumulating_texture_updates(&self) -> bool {
        self.is_accumulating_texture_updates.get()
    }

    // ---- queries -------------------------------------------------------------------------

    /// Whether the vertex at (`x`, `z`) is underwater. Coordinates outside the stored bounds are never water; otherwise the vertex is water when its water depth is above zero.
    pub fn is_water_vertex_at(&self, x: u32, z: u32) -> bool {
        if self.vert_count_x.get() <= x || self.vert_count_z.get() <= z {
            return false;
        }
        let i = self.vert_count_x.get().wrapping_mul(z).wrapping_add(x).cast_signed();
        self.water().water.borrow()[i64::from(i).wrap::<usize>()].depth > 0.0
    }

    /// Whether the whole cell at (`x`, `z`) is hidden. Coordinates outside the cell range are never hidden; otherwise the cell is hidden only when both triangle-hidden bits (`0x60`) of its vertex are set.
    pub fn is_whole_cell_hidden(&self, x: u32, z: u32) -> bool {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return false;
        }
        let i = z.wrapping_mul(self.vert_count_x.get()).wrapping_add(x).cast_signed();
        self.vertices.borrow()[i64::from(i).wrap::<usize>()].flags & 0x60 == 0x60
    }

    /// Whether a point is hidden. Finds the cell containing the point by dividing by the 16-unit cell width and clamping to the cell counts, then tests which triangle the offset falls in.
    /// Without the flip bits (`0x3000`), the triangle is `fz < fx` (`0x40`) when that holds, otherwise `0x20`. With the flip bits set, it is decided by `fx + fz > 16`.
    pub fn is_point_hidden(&self, x: f32, z: f32) -> bool {
        let cx = (gray_image_floor(x * 0.0625).cast_unsigned()).min(self.last_cell_x.get());
        let cz = (gray_image_floor(0.0625 * z).cast_unsigned()).min(self.last_cell_z.get());
        let fx = x - cx.to_f32_lossy() * 16.0;
        let fz = z - cz.to_f32_lossy() * 16.0;
        let i = self.get_vert_index(cx.cast_signed(), cz.cast_signed());
        let flags = self.vertices.borrow()[i64::from(i).wrap::<usize>()].flags;
        let upper = fx + fz > 16.0;
        let odd = !(fz >= fx);
        let bit: u16 = if (flags >> 8) & 0x30 == 0 {
            if odd { 64 } else { 32 }
        } else if upper {
            64
        } else {
            32
        };
        bit & flags != 0
    }

    /// Number of vertices in the inclusive rect whose water depth is above zero.
    pub fn number_of_water_vertices_in_rect(&self, r: &GridRect<i32>) -> i32 {
        let mut z = r.y1;
        if z > r.y2 {
            return 0;
        }
        let w = self.vert_count_x.get().cast_signed();
        let water = self.water();
        let water = water.water.borrow();
        let mut n = 0;
        loop {
            let row = w.wrapping_mul(z);
            let end = r.x2.wrapping_add(row);
            if row.wrapping_add(r.x1) <= end {
                let mut i = i64::from(row.wrapping_add(r.x1));
                loop {
                    n += i32::from(water[i.wrap::<usize>()].depth > 0.0);
                    i += 1;
                    if i > i64::from(end) {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z = z.wrapping_add(1);
            if !more {
                return n;
            }
        }
    }

    /// Splits the flat vertex index `i` into `x` (the remainder) and `z` (the quotient) using the row length, writes both through the out-parameters, and returns the quotient as well.
    pub fn get_vertex(&self, i: i32, x: &mut i32, z: &mut i32) -> i32 {
        let w = self.vert_count_x.get();
        *z = (i.cast_unsigned() / w).cast_signed();
        *x = (i.cast_unsigned() % w).cast_signed();
        *z
    }

    /// Whether (`x`, `z`) lies inside the terrain: `0 <= x` and `x` within the X extent, and `0 <= z` and `z` within the Z extent. NaN is outside.
    pub fn location_is_in_bounds(&self, x: f32, z: f32) -> bool {
        if x >= 0.0 && z >= 0.0 && self.world_size_x.get() >= x {
            return self.world_size_z.get() >= z;
        }
        false
    }

    /// Index of the grid cell containing (`x`, `z`): the row (`z / 16`, truncated) times the row length, plus the column (`x / 16`, truncated).
    pub fn get_terrain_grid_index(&self, x: f32, z: f32) -> i32 {
        f2i(z * 0.0625).wrapping_mul(self.vert_count_x.get().cast_signed()).wrapping_add(f2i(x * 0.0625))
    }

    // ---- altitudes and water -------------------------------------------------------------

    /// Recomputes water depth over the rect: where altitude is below sea level, depth is sea level minus altitude; elsewhere depth is zero.
    pub fn recompute_water_level(&self, r: &GridRect<i32>) {
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        let sea = self.sea_level.get();
        let water = self.water();
        loop {
            let mut x = r.x1;
            if x <= r.x2 {
                loop {
                    let i = i64::from((self.vert_count_x.get().cast_signed()).wrapping_mul(z).wrapping_add(x))
                        .wrap::<usize>();
                    let h = self.vertices.borrow()[i].altitude;
                    water.water.borrow_mut()[i].depth = if h < sea { sea - h } else { 0.0 };
                    let more = x < r.x2;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z = z.wrapping_add(1);
            if !more {
                return;
            }
        }
    }

    /// Redisplays the area spanned by two points. The rect runs from the smaller to the larger coordinate plus one, with the far side clamped to the grid size, and is passed to the rect overload.
    pub fn redisplay_terrain_points(
        &self,
        a: bool,
        b: bool,
        p: &GridPoint<i32>,
        q: &GridPoint<i32>,
        flags: u32,
    ) -> bool {
        let (x1, xmax) = if p.x > q.x { (q.x, p.x) } else { (p.x, q.x) };
        let (y1, ymax) = if p.y > q.y { (q.y, p.y) } else { (p.y, q.y) };
        let mut r = GridRect { x1, y1, x2: xmax.wrapping_add(1), y2: ymax.wrapping_add(1) };
        if r.x2.cast_unsigned() > self.cell_count_x.get().cast_unsigned() {
            r.x2 = self.cell_count_x.get();
        }
        if r.y2.cast_unsigned() > self.cell_count_z.get().cast_unsigned() {
            r.y2 = self.cell_count_z.get();
        }
        self.redisplay_terrain_rect(a, b, &r, flags)
    }

    /// Copies the water depths of the rect into the per-vertex temporary array.
    pub fn save_water_levels_in_temp_array(&self, r: &GridRect<i32>) {
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        let water = self.water();
        loop {
            if r.x1 <= r.x2 {
                let mut i = i64::from(r.x1.wrapping_add((self.vert_count_x.get().cast_signed()).wrapping_mul(z)));
                let mut x = r.x1 - 1;
                loop {
                    let d = water.water.borrow()[i.wrap::<usize>()].depth;
                    self.water_levels_temp.borrow_mut()[i.wrap::<usize>()] = d;
                    i += 1;
                    x += 1;
                    if x >= r.x2 {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z = z.wrapping_add(1);
            if !more {
                return;
            }
        }
    }

    /// Sets the altitude of vertex `i`. Locked vertices (flag `0x4000`) are left unchanged. Where there was water, the old water level (altitude plus depth) is kept. Dry vertices take the sea level, but only when it is above the new altitude.
    /// An index outside the vertex grid and a NaN altitude are ignored; an infinite or absurdly large altitude is clamped to [`MAX_TERRAIN_ALTITUDE`].
    pub fn set_altitude(&self, i: i32, h: f32) {
        let Ok(i) = usize::try_from(i) else { return };
        let Some(h) = clamp_terrain_altitude(h) else { return };
        let mut v = self.vertices.borrow_mut();
        if i >= v.len() || i >= self.water().water.borrow().len() {
            return;
        }
        if v[i].flags & 0x4000 != 0 {
            return;
        }
        let water = self.water();
        let mut w = water.water.borrow_mut();
        let mut level = v[i].altitude + w[i].depth;
        v[i].altitude = h;
        if !(w[i].depth > 0.0) {
            level = self.sea_level.get();
            if !(level > h) {
                return;
            }
        }
        w[i].depth = level - h;
    }

    /// Sets the altitude of every vertex in the rect. If `redisplay` is set, recomputes the water level over the rect and redisplays it with the given flags.
    pub fn set_altitude_rect(&self, r: &mut GridRect<i32>, h: f32, redisplay: bool, flags: u32) {
        let mut z = r.y1;
        if z <= r.y2 {
            loop {
                let mut x = r.x1;
                if x <= r.x2 {
                    loop {
                        self.set_altitude((self.vert_count_x.get().cast_signed()).wrapping_mul(z).wrapping_add(x), h);
                        let more = x < r.x2;
                        x = x.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = z < r.y2;
                z = z.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        if !redisplay {
            return;
        }
        self.recompute_water_level(r);
        let _ = self.redisplay_terrain_rect(true, true, r, flags);
    }

    /// Raises or lowers the vertex at (`x`, `z`) to altitude `h`, using a row length of grid width plus one.
    /// A vertex outside the grid and a NaN altitude are ignored; an infinite or absurdly large altitude is clamped to [`MAX_TERRAIN_ALTITUDE`].
    pub fn set_altitude_at_vertex(&self, x: i32, z: i32, h: f32) {
        let i = self.cell_count_x.get().wrapping_add(1).wrapping_mul(z).wrapping_add(x);
        let Some(h) = clamp_terrain_altitude(h) else { return };
        let Some(cur) = usize::try_from(i).ok().and_then(|i| self.vertices.borrow().get(i).map(|v| v.altitude)) else {
            return;
        };
        if h > cur {
            self.raise_vertex(i.cast_unsigned(), h - cur);
            return;
        }
        if cur > h {
            self.lower_vertex(i.cast_unsigned(), cur - h);
        }
    }

    /// Sets or clears the lock flag (`0x4000`) over the rect. Because this flag pins each cell's diagonal split, the cells in the rect are re-split immediately.
    pub fn lock_altitude(&self, r: &GridRect<i32>, lock: bool) {
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        let resplit = crate::cell_diagonal::split_follows_altitudes() && self.view_initialized.get() != 0;
        loop {
            let mut x = r.x1;
            if x <= r.x2 {
                loop {
                    let i = i64::from((self.vert_count_x.get().cast_signed()).wrapping_mul(z).wrapping_add(x))
                        .wrap::<usize>();
                    let mut v = self.vertices.borrow_mut();
                    let f = v[i].flags;
                    v[i].flags = if lock { f | 0x4000 } else { f & 0xbfff };
                    drop(v);
                    if resplit && (0..self.cell_count_x.get()).contains(&x) && (0..self.cell_count_z.get()).contains(&z)
                    {
                        self.view().borrow().set_triangle_indices_for_cell(z, x);
                    }
                    let more = x < r.x2;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z = z.wrapping_add(1);
            if !more {
                return;
            }
        }
    }

    /// Sets the water surface display state. When the state changes, it is stored and a display-state message is posted carrying the new state.
    pub fn set_water_surface_display_state(&self, on: bool) {
        if (self.water_surface_display_state.get() != 0) == on {
            return;
        }
        self.water_surface_display_state.set(u8::from(on));
        if let Some(ms2) = ms2() {
            ms2.post(&msg::WaterSurfaceDisplay { shown: on }, false);
        }
    }

    /// Stores whether plumbing info is displayed.
    pub fn set_plumbing_info_display_state(&self, on: bool) {
        DISPLAY_PLUMBING_INFO.with(|c| c.set(on));
    }

    /// Starts accumulating texture updates if not already doing so, and empties the pending update rect.
    pub fn start_accumulating_texture_updates(&self) {
        if self.is_accumulating_texture_updates.get() {
            return;
        }
        self.is_accumulating_texture_updates.set(true);
        self.accumulated_texture_rect.set(empty_rect());
        self.accumulated_altitudes_changed.set(false);
        self.accumulated_water_changed.set(false);
        self.accumulated_edit_flags.set(0);
    }

    /// Starts a flood. Saves the current water levels, clears a counter, sets the flood rect to {20, 20, 40, 40}, adds 500 of water depth over [20, 40) x [20, 40), sets the flood state to 1, and runs one flood flow step.
    pub fn start_flood(&self) -> u64 {
        self.save_water_levels_in_temp_array(&self.terrain_rect.get());
        self.flood_step.set(0);
        self.flood_rect.set(GridRect { x1: 20, y1: 20, x2: 40, y2: 40 });
        let water = self.water();
        let mut z = 20;
        loop {
            let r = self.flood_rect.get();
            let mut x = r.x1;
            if x < r.x2 {
                loop {
                    let i = i64::from((self.vert_count_x.get().cast_signed()).wrapping_mul(z).wrapping_add(x))
                        .wrap::<usize>();
                    let mut w = water.water.borrow_mut();
                    w[i].depth += 500.0;
                    x += 1;
                    if x >= self.flood_rect.get().x2 {
                        break;
                    }
                }
            }
            z += 1;
            if z >= self.flood_rect.get().y2 {
                break;
            }
        }
        self.flood_started.set(1);
        self.do_flood_flow_step()
    }

    // ---- persistence ---------------------------------------------------------------------

    /// Writes the terrain: a uint16 version of 2, then the view serialized, then the stream's segment is saved.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let view = self.terrain_view_com.borrow().clone();
        write_serializable_rc(s, view.as_ref());
        let seg = o_stream_segment(s);
        self.save(seg.as_ref())
    }

    /// Reads the terrain: reads a uint16 version and rejects versions above 2. Then reads the view, loads the stream's segment, and returns that result.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut v = 0u16;
        s.get_uint16(&mut v);
        if v > 2 {
            return false;
        }
        let view = read_terrain_view_com(s);
        *self.terrain_view_com.borrow_mut() = view;
        let seg = i_stream_segment(s);
        self.load(seg.as_ref())
    }

    /// Saves the misc terrain data as a version 2 record: two uint32 fields, a signed int, and three float32 values.
    pub fn save_misc_terrain_data(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoSaveStream::new(seg, TERRAIN_MISC_TYPE, TERRAIN_RECORD_GROUP, 3, 2);
        if !st.is_open() {
            return false;
        }
        let s = st.output_stream.clone().expect("open");
        s.set_uint32(self.vert_count_x.get());
        s.set_uint32(self.vert_count_z.get());
        s.set_sint32(self.terrain_type.get());
        s.set_float32(self.min_height.get());
        s.set_float32(self.max_height.get());
        s.set_float32(self.misc_terrain_value.get());
        true
    }

    /// Saves the altitudes as a version 2 record of float32 values.
    pub fn save_altitudes(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoSaveStream::new(seg, TERRAIN_ALTITUDES_TYPE, TERRAIN_RECORD_GROUP, 1, 2);
        if !st.is_open() {
            return false;
        }
        let s = st.output_stream.clone().expect("open");
        let v = self.vertices.borrow();
        for i in 0..self.vertex_count.get() as usize {
            s.set_float32(v[i].altitude);
        }
        true
    }

    /// Saves the vertex flags as a version 1 record of uint16 values.
    pub fn save_vertex_properties(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoSaveStream::new(seg, TERRAIN_VERTEX_PROPERTIES_TYPE, TERRAIN_RECORD_GROUP, 2, 1);
        if !st.is_open() {
            return false;
        }
        let s = st.output_stream.clone().expect("open");
        let v = self.vertices.borrow();
        for i in 0..self.vertex_count.get() as usize {
            s.set_uint16(v[i].flags);
        }
        true
    }

    /// Saves the altitudes of one edge as a version 1 record, with record id 100 plus the edge index. Edges 0 and 2 (the west and east columns, x = 0 or x = max) write a uint32 and then the column's altitudes, stepping by the row length. Edges 1 and 3 (the north and south rows, z = 0 or z = max) write a uint32 and then the row's altitudes.
    pub fn save_edge_altitudes(&self, edge: i32, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st =
            AutoSaveStream::new(seg, TERRAIN_ALTITUDES_TYPE, TERRAIN_RECORD_GROUP, (edge + 100).cast_unsigned(), 1);
        if !st.is_open() {
            return false;
        }
        let s = st.output_stream.clone().expect("open");
        let w = self.vert_count_x.get().cast_signed();
        let v = self.vertices.borrow();
        if edge | 2 == 2 {
            let mut last = self.cell_count_z.get().wrapping_mul(w);
            let mut i = 0;
            if edge == 2 {
                i = self.cell_count_x.get();
                last = last.wrapping_add(i);
            }
            s.set_uint32(self.vert_count_z.get());
            while i <= last {
                s.set_float32(v[i64::from(i).wrap::<usize>()].altitude);
                i = i.wrapping_add(w);
            }
        } else {
            let mut last = self.cell_count_x.get();
            let mut i = 0;
            if edge == 3 {
                i = w.wrapping_mul(self.cell_count_z.get());
                last = last.wrapping_add(i);
            }
            s.set_uint32(w.cast_unsigned());
            if i <= last {
                let mut k = i64::from(i);
                loop {
                    s.set_float32(v[k.wrap::<usize>()].altitude);
                    k += 1;
                    if k > i64::from(last) {
                        break;
                    }
                }
            }
        }
        true
    }

    /// Saves the misc data, altitudes, vertex properties, and all four edges, then returns true.
    pub fn save(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        self.save_misc_terrain_data(seg);
        self.save_altitudes(seg);
        self.save_vertex_properties(seg);
        for edge in 0..4 {
            self.save_edge_altitudes(edge, seg);
        }
        true
    }

    /// Loads the misc terrain data, reversing the save. A version of 1 or lower with a terrain type above 0 resets the type to 0. The altitude count is set to width times depth.
    pub fn load_misc_terrain_data(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoLoadStream::new(seg, TERRAIN_MISC_TYPE, TERRAIN_RECORD_GROUP, 3);
        if !st.is_open() {
            return false;
        }
        let s = st.stream.clone().expect("open");
        let (mut x, mut z) = (self.vert_count_x.get(), self.vert_count_z.get());
        s.get_uint32(&mut x);
        s.get_uint32(&mut z);
        let mut stored_type = 0i32;
        s.get_sint32(&mut stored_type);
        let (mut min_h, mut max_h, mut misc) =
            (self.min_height.get(), self.max_height.get(), self.misc_terrain_value.get());
        s.get_float32(&mut min_h);
        s.get_float32(&mut max_h);
        s.get_float32(&mut misc);
        // A vertex grid side is at most 4096 cells + 1; anything else is a corrupt save, and the
        // product of the two sides then fits a u32 without wrapping.
        if s.get_error() || !(2..=MAX_VERTS_PER_SIDE).contains(&x) || !(2..=MAX_VERTS_PER_SIDE).contains(&z) {
            return false;
        }
        self.vert_count_x.set(x);
        self.vert_count_z.set(z);
        self.min_height.set(min_h);
        self.max_height.set(max_h);
        self.misc_terrain_value.set(misc);
        // Only terrain type 0 exists, so whatever type the save stores, the terrain stays on it.
        self.terrain_type.set(0);
        self.vertex_count.set(x * z);
        true
    }

    /// Loads the altitudes when the record is open and at version 2. Allocates zeroed vertices if none exist, then reads a float32 into each altitude.
    pub fn load_altitudes(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoLoadStream::new(seg, TERRAIN_ALTITUDES_TYPE, TERRAIN_RECORD_GROUP, 1);
        if !(st.is_open() && st.version == 2) {
            return false;
        }
        let n = self.vertex_count.get() as usize;
        let mut v = self.vertices.borrow_mut();
        if v.is_empty() {
            *v = vec![TVertex::default(); n];
        }
        let s = st.stream.clone().expect("open");
        for e in v.iter_mut().take(n) {
            s.get_float32(&mut e.altitude);
        }
        true
    }

    /// Loads the vertex flags when the record is open, at version 1, and vertices exist. Reads a uint16 into each vertex's flags.
    pub fn load_vertex_properties(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoLoadStream::new(seg, TERRAIN_VERTEX_PROPERTIES_TYPE, TERRAIN_RECORD_GROUP, 2);
        if !(st.is_open() && st.version == 1 && !self.vertices.borrow().is_empty()) {
            return false;
        }
        let s = st.stream.clone().expect("open");
        let n = self.vertex_count.get() as usize;
        let mut v = self.vertices.borrow_mut();
        for e in v.iter_mut().take(n) {
            s.get_uint16(&mut e.flags);
        }
        true
    }

    /// Loads the misc data, altitudes, and vertex properties, each only if the previous one loaded. Stores the result and returns true.
    pub fn load(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let ok = self.load_misc_terrain_data(seg) && self.load_altitudes(seg) && self.load_vertex_properties(seg);
        self.loaded.set(ok);
        true
    }

    /// Loads one edge's altitudes from the persist record keyed by 100 + `edge` (version 1): reads a u32 count, resizes the vector to it, then reads each float. It uses no terrain state, so it is an associated function.
    pub fn load_edge_altitudes(edge: i32, seg: Option<&Rc<dyn PersistDBSegment>>, out: &mut Vec<f32>) -> bool {
        let st = AutoLoadStream::new(seg, TERRAIN_ALTITUDES_TYPE, TERRAIN_RECORD_GROUP, (edge + 100).cast_unsigned());
        if !(st.is_open() && st.version == 1) {
            return false;
        }
        let s = st.stream.clone().expect("open");
        let mut n = 0u32;
        s.get_uint32(&mut n);
        if n > MAX_VERTS_PER_SIDE || s.get_error() {
            return false;
        }
        out.resize(n as usize, 0.0);
        for e in out.iter_mut() {
            s.get_float32(e);
        }
        true
    }

    /// Clears the vertex property flags in mask `0xffe7`, then saves.
    pub fn save_obliterated(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        self.clear_vertex_property_flags(&self.terrain_rect.get(), 0xffe7);
        self.save(seg)
    }

    /// Delegates straight to the segment's load routine.
    pub fn load_obliterated(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        self.load(seg)
    }

    // ---- edge reconcilliation ------------------------------------------------------------

    /// Gets the city's position and size in tiles, scaled by 64 into vertex units.
    pub fn get_city_vert_rect(city: &dyn RegionalCityInterface, r: &mut GridRect<i32>) {
        city.get_position(&mut r.x1, &mut r.y1);
        r.x1 <<= 6;
        r.y1 <<= 6;
        let (mut w, mut h) = (0, 0);
        city.get_city_size(&mut w, &mut h);
        r.x2 = (w << 6).wrapping_add(r.x1);
        r.y2 = (h << 6).wrapping_add(r.y1);
    }

    /// The two end points of the edge a city tile shares with a neighbouring tile: a vertical shared
    /// edge (the neighbour's x2 equals the city's x1, or its x1 equals the city's x2) or a horizontal
    /// one; the overlap along the other axis gives the points. `None` when no edge is shared.
    pub fn edge_shared_with_neighboring_city(
        city: &GridRect<i32>,
        other: &GridRect<i32>,
    ) -> Option<(GridPoint<i32>, GridPoint<i32>)> {
        let (mut p, mut q) = (GridPoint { x: 0, y: 0 }, GridPoint { x: 0, y: 0 });
        let mut x = other.x2;
        if x != city.x1 {
            x = other.x1;
            if x != city.x2 {
                let mut z = other.y2;
                if z != city.y1 {
                    z = other.y1;
                    if z != city.y2 {
                        return None;
                    }
                }
                q.y = z;
                p.y = z;
                p.x = if other.x1 < city.x1 { city.x1 } else { other.x1 };
                q.x = if city.x2 < other.x2 { city.x2 } else { other.x2 };
                return Some((p, q));
            }
        }
        q.x = x;
        p.x = x;
        p.y = if other.y1 < city.y1 { city.y1 } else { other.y1 };
        q.y = if city.y2 < other.y2 { city.y2 } else { other.y2 };
        Some((p, q))
    }

    /// Walks the shared edge from `p` to `q`. Each key is the vertex inside the city's rect (row width x2 - x1 + 1; steps by 1 along a horizontal edge). Each value is the neighbour's edge altitude, indexed from the neighbour's x1 or y1. Keeps the largest value per key.
    pub fn compute_max_heights_for_edge_vertices_on_edge(
        city: &GridRect<i32>,
        other: &GridRect<i32>,
        p: &GridPoint<i32>,
        q: &GridPoint<i32>,
        heights: &[f32],
        map: &mut BTreeMap<i32, f32>,
    ) {
        let mut step = city.x2 - city.x1 + 1;
        let mut key = p.x - city.x1 + (p.y - city.y1).wrapping_mul(step);
        let mut n = q.y - p.y;
        let (start, origin) = if n == 0 {
            n = q.x - p.x;
            step = 1;
            (p.x, other.x1)
        } else {
            (p.y, other.y1)
        };
        if n < 0 {
            return;
        }
        let mut k = i64::from(start).wrapping_sub(i64::from(origin));
        let mut i = 0;
        loop {
            map_raise(map, key, heights[k.wrap::<usize>()]);
            key = key.wrapping_add(step);
            k += 1;
            let more = i != n;
            i += 1;
            if !more {
                break;
            }
        }
    }

    /// Reads the neighbour's vertex rect and opens its save file. Loads the neighbour's opposite edge (`(edge + 2) % 4`) into a 257-float vector. When there is a shared edge, the edge walk above is used. The save is closed afterwards.
    pub fn compute_max_heights_for_edge_vertices(
        &self,
        edge: i32,
        city: &GridRect<i32>,
        other: &dyn RegionalCityInterface,
        map: &mut BTreeMap<i32, f32>,
    ) {
        let mut path = EngineString::new();
        let mut heights = vec![0.0f32; 257];
        let mut orect = GridRect::default();
        Self::get_city_vert_rect(other, &mut orect);
        other.get_city_save_file_path(&mut path);
        if let Some(seg) = open_save_game(&path, false, true) {
            if Self::load_edge_altitudes((edge + 2) % 4, Some(&seg), &mut heights)
                && let Some((p, q)) = Self::edge_shared_with_neighboring_city(city, &orect)
            {
                Self::compute_max_heights_for_edge_vertices_on_edge(city, &orect, &p, &q, &heights, map);
            }
            close_save_game(&*seg);
        }
    }

    /// Raises the 65 vertices of the edge facing the empty tile at (nx, nz) to `h`. Edges 0 and 2 are columns walked in steps of 80, starting at row (nz - cz) * 64 (edge 2 is offset by 64). Edges 1 and 3 are rows walked by 1, starting at column (nx - cx) * 64 (edge 3 is further offset by 68 * 80).
    #[allow(clippy::too_many_arguments)]
    pub fn update_max_heights_for_edge_vertices_assuming_default_neighbor_ht(
        &self,
        edge: i32,
        cx: i32,
        cz: i32,
        nx: i32,
        nz: i32,
        h: f32,
        map: &mut BTreeMap<i32, f32>,
    ) {
        let w = self.vert_count_x.get().cast_signed();
        let (mut key, step) = if edge & 1 == 0 {
            let mut k = (nz - cz).wrapping_mul(w) << 6;
            if edge == 2 {
                k = k.wrapping_add(self.cell_count_x.get());
            }
            (k, w)
        } else {
            let mut k = (nx - cx) << 6;
            if edge == 3 {
                k = k.wrapping_add(self.cell_count_z.get().wrapping_mul(w));
            }
            (k, 1)
        };
        for _ in 0..65 {
            map_raise(map, key, h);
            key = key.wrapping_add(step);
        }
    }

    /// For the four edges of the city (in region tiles), every neighbour city met for the first time contributes its edge heights via the max-heights walk. An empty tile contributes the region's base height times kImageImportScaleFactor when `default_neighbors` is set.
    /// Vertices already at the target height are dropped. Once every entry is at or within kEdgeReconcilliationHtDifferenceThreshold of the target, the whole map is cleared.
    pub fn compute_edge_vertices_to_reconcile(&self, map: &mut BTreeMap<i32, f32>, default_neighbors: bool) {
        let Some(app) = ctx().try_sc4() else { return };
        let Some(region) = app.get_region() else { return };
        let mut bounds = GridRect::default();
        region.get_bounding_rect(&mut bounds);
        let city = app.get_regional_city().expect("SL::spSC4->GetRegionalCity()");
        let mut city_rect = GridRect::default();
        Self::get_city_vert_rect(&*city, &mut city_rect);
        let (mut cx, mut cz, mut cw, mut ch) = (0, 0, 0, 0);
        city.get_position(&mut cx, &mut cz);
        city.get_city_size(&mut cw, &mut ch);
        let base = region.get_base_terrain_height().to_f32_lossy() * tunables().image_import_scale_factor;
        // std::set<RegionalCityInterface*>: membership only (its order is never read).
        let mut seen: Vec<*const ()> = Vec::new();
        for edge in 0..=3usize {
            let (count, mut x, mut z) = if edge.trunc::<i32>() | 2 == 2 {
                (ch, if edge == 0 { cx - 1 } else { cx + cw }, cz)
            } else {
                (cw, cx, if edge == 1 { cz - 1 } else { cz + ch })
            };
            if count > 0 && bounds.x1 <= x && bounds.y1 <= z && bounds.x2 >= x && bounds.y2 >= z {
                let mut k = 0;
                loop {
                    let (ex, ez) = (x, z);
                    match region.get_city(ex, ez) {
                        Some(other) => {
                            let id = Rc::as_ptr(&other).cast::<()>();
                            if !seen.contains(&id) {
                                seen.push(id);
                                self.compute_max_heights_for_edge_vertices(
                                    edge.trunc::<i32>(),
                                    &city_rect,
                                    &*other,
                                    map,
                                );
                            }
                        }
                        None => {
                            if default_neighbors {
                                self.update_max_heights_for_edge_vertices_assuming_default_neighbor_ht(
                                    edge.trunc::<i32>(),
                                    cx,
                                    cz,
                                    ex,
                                    ez,
                                    base,
                                    map,
                                );
                            }
                        }
                    }
                    k += 1;
                    x = K_EDGE_X_INCREMENT[edge] + ex;
                    z = K_EDGE_Z_INCREMENT[edge] + ez;
                    if k >= count {
                        break;
                    }
                }
            }
        }
        let threshold = read_statics_19d().k_edge_reconcilliation_ht_difference_threshold;
        let mut equal: Vec<i32> = Vec::new();
        let mut close = 0usize;
        {
            let v = self.vertices.borrow();
            for (&k, &h) in map.iter() {
                let alt = v[i64::from(k).wrap::<usize>()].altitude;
                if alt == h {
                    equal.push(k);
                    close += 1;
                } else if threshold >= (alt - h).abs() {
                    close += 1;
                }
            }
        }
        if close == map.len() {
            map.clear();
        } else {
            for k in &equal {
                map.remove(k);
            }
        }
    }

    /// For each vertex of the map, in key order, the radius is kEdgeReconcilliationSmoothingRadiusVsHeightDiff(|target - altitude|), truncated to int. The square of vertices around it (clamped to 0 and the vertex grid bounds) goes into `verts` row by row. The cells (one more row and column below, clamped to the cell bounds) go into `cells`, in insertion order.
    pub fn compute_cells_and_verts_affected_by_reconcilliation(
        &self,
        map: &BTreeMap<i32, f32>,
        cells: &mut UnorderedSet<i32>,
        verts: &mut UnorderedSet<i32>,
    ) {
        let w = self.vert_count_x.get();
        for (&k, &target) in map {
            let z = (k.cast_unsigned() / w).cast_signed();
            let x = (k.cast_unsigned() % w).cast_signed();
            let alt = self.vertices.borrow()[i64::from(k).wrap::<usize>()].altitude;
            let curve_out = with_statics(|s| {
                response_curve_output(&s.edge_reconcilliation_smoothing_radius_vs_height_diff, (target - alt).abs())
            });
            let r = f2i(curve_out);
            let mut z0 = (z.wrapping_sub(r)).max(0);
            let mut cz0 = if z <= r { 0 } else { z0 - 1 };
            let x0 = (x.wrapping_sub(r)).max(0);
            let cx0 = if x <= r { 0 } else { x0 - 1 };
            let f40 = self.cell_count_x.get().cast_unsigned();
            let f44 = self.cell_count_z.get().cast_unsigned();
            let x1 = (x.wrapping_add(r).cast_unsigned()).min(f40);
            let zr = z.wrapping_add(r);
            let z1 = if zr.cast_unsigned() > f44 { f44.cast_signed() } else { zr };
            let cx1 = x1.min(self.last_cell_x.get());
            let cz1 =
                if z1.cast_unsigned() <= self.last_cell_z.get() { z1 } else { self.last_cell_z.get().cast_signed() };
            if z0 <= z1 {
                loop {
                    let row = (w.cast_signed()).wrapping_mul(z0);
                    let mut i = row.wrapping_add(x0);
                    let end = row.wrapping_add(x1.cast_signed());
                    while i <= end {
                        verts.insert(i);
                        i += 1;
                    }
                    let more = z0 < z1;
                    z0 += 1;
                    if !more {
                        break;
                    }
                }
            }
            while cz0 <= cz1 {
                let row = f40.wrapping_mul(cz0.cast_unsigned());
                let mut i = row.wrapping_add(cx0.cast_unsigned()).cast_signed();
                let end = row.wrapping_add(cx1).cast_signed();
                while i <= end {
                    cells.insert(i);
                    i += 1;
                }
                cz0 += 1;
            }
        }
    }

    /// With a view present, each cell in the set is marked selected. Cell indices are divided by 64: x is the remainder and z the quotient. Cells are passed to `MarkSelected` in set order.
    pub fn highlight_cells_affected_by_edge_reconcilliation(&self, cells: &UnorderedSet<i32>) {
        let Some(view) = self.terrain_view.borrow().clone() else { return };
        let cw = self.cell_count_x.get().cast_unsigned();
        let pts: Vec<GridPoint<i32>> = cells
            .iter()
            .map(|&c| GridPoint {
                x: (c.cast_unsigned() % cw).cast_signed(),
                y: (c.cast_unsigned() / cw).cast_signed(),
            })
            .collect();
        view.borrow().mark_selected_cells(&pts, 0, true);
    }

    /// Sets the altitude of every map entry, then computes the bounds of the vertex set. Set vertices that are off the terrain border and not in the map get mark 1. Smoothens the marked region with kEdgeReconcilliationSmoothingIterations, clears flag 1 over the bounds, and redisplays the terrain over the bounds.
    pub fn lock_edge_vertices_and_smoothen(&self, map: &BTreeMap<i32, f32>, verts: &UnorderedSet<i32>) {
        let mut r = empty_rect();
        for (&k, &h) in map {
            self.set_altitude(k, h);
        }
        let w = self.vert_count_x.get();
        for &i in verts.iter() {
            let z = (i.cast_unsigned() / w).cast_signed();
            let x = (i.cast_unsigned() % w).cast_signed();
            if r.x1 > x {
                r.x1 = x;
            }
            if r.x2 < x {
                r.x2 = x;
            }
            if r.y1 > z {
                r.y1 = z;
            }
            if r.y2 < z {
                r.y2 = z;
            }
            if x != 0
                && !map.contains_key(&i)
                && w <= i.cast_unsigned()
                && x != self.cell_count_x.get()
                && z != self.cell_count_z.get()
            {
                self.vertices.borrow_mut()[i64::from(i).wrap::<usize>()].flags |= 1;
            }
        }
        self.smoothen_marked_region(
            &r,
            read_statics_19d().k_edge_reconcilliation_smoothing_iterations.cast_signed(),
            1,
        );
        self.clear_vertex_property_flags(&r, 1);
        let _ = self.redisplay_terrain_rect(true, true, &r, 1);
    }

    /// Only runs when popup dialogs are enabled.
    /// Builds the edge map with `default_neighbors`. With `inform` and no mismatch, shows the 'no mismatch' dialog and stops. A mismatch with `inform` unset and `ask` set is decided by the 'mismatch' dialog; otherwise proceeding is the same as a mismatch.
    /// When proceeding, computes the affected cells and vertices. Without `ask`, locks and smoothens them. With `ask`, highlights the cells, shows the 'damage' dialog, clears the view's current selections, and locks and smoothens only if accepted.
    /// Finally posts the completion message with `inform`, `mismatch`, done and 0.
    pub fn reconcile_edges_with_neighboring_cities(&self, inform: bool, ask: bool, default_neighbors: bool) {
        use crate::edge_reconcilliation_ui::{
            STEEdgeReconcileInformDamage, STEEdgeReconcileInformMismatch, STEEdgeReconcileInformNoMismatch,
        };
        let enabled = ctx().try_sc4().is_some_and(|a| a.get_popup_dialogs_enabled());
        if !enabled {
            return;
        }
        let mut map: BTreeMap<i32, f32> = BTreeMap::new();
        let mut verts: UnorderedSet<i32> = UnorderedSet::new();
        let mut cells: UnorderedSet<i32> = UnorderedSet::new();
        self.compute_edge_vertices_to_reconcile(&mut map, default_neighbors);
        let mismatch = !map.is_empty();
        if inform && !mismatch {
            let d = STEEdgeReconcileInformNoMismatch::new();
            d.add_ref();
            d.do_dialog();
            d.release();
        }
        let proceed = if mismatch && !inform && ask {
            let d = STEEdgeReconcileInformMismatch::new();
            d.add_ref();
            let r = d.do_dialog();
            d.release();
            r
        } else {
            mismatch
        };
        let done = if proceed {
            self.compute_cells_and_verts_affected_by_reconcilliation(&map, &mut cells, &mut verts);
            if ask {
                self.highlight_cells_affected_by_edge_reconcilliation(&cells);
                let d = STEEdgeReconcileInformDamage::new();
                d.add_ref();
                let ok = d.do_dialog();
                if let Some(view) = self.terrain_view.borrow().clone() {
                    view.borrow().clear_current_selections();
                }
                d.release();
                if ok {
                    self.lock_edge_vertices_and_smoothen(&map, &verts);
                }
                ok
            } else {
                self.lock_edge_vertices_and_smoothen(&map, &verts);
                true
            }
        } else {
            false
        };
        self.post_message_a(MSG_EDGES_RECONCILED, u64::from(inform), u64::from(mismatch), u64::from(done), 0);
    }
}

// R-O3-01: Shutdown and the destructor.

mod r_o3_01 {
    use super::*;
    use crate::msgs;
    use av_api::msg;
    use framework::message2::{MessageId, Subscriptions};
    use framework::message2::{MessageTarget2Interface, TargetRef};
    use framework::{match_msg, subscriptions};

    /// Tick priority of the terrain in `SL::ATM()` (`movl $0xc0`, Init and Shutdown).
    pub const TICK_PRIORITY: u32 = 0xc0;

    /// The `SL::spMS2` notifications removed by Shutdown, in order. 0x0c4a6af3 is removed even though Init never adds it.
    pub const SHUTDOWN_NOTIFICATIONS: Subscriptions = subscriptions![
        msg::CityPostInit,
        msg::ViewChanged,
        msgs::Erosion,
        msg::TemperatureCycle,
        msgs::GetAltitudeCommand,
        msgs::SetAltitudeCommand,
        msgs::GetCellAltitudeCommand,
        msgs::SetCellAltitudeCommand,
        msgs::GetSeaLevelCommand,
        msgs::SetSeaLevelCommand,
        msgs::ApplyTerrainBrushCommand,
    ];

    /// The `SL::spMS2` notifications Init adds, in order.
    pub const INIT_NOTIFICATIONS: Subscriptions = subscriptions![
        msg::CityPostInit,
        msgs::Erosion,
        msg::TemperatureCycle,
        msg::ViewChanged,
        msgs::GetAltitudeCommand,
        msgs::SetAltitudeCommand,
        msgs::GetCellAltitudeCommand,
        msgs::GetSeaLevelCommand,
        msgs::SetSeaLevelCommand,
        msgs::ApplyTerrainBrushCommand,
    ];

    /// The names Init registers with COMMANDS (description null).
    pub const COMMAND_NAMES: [&str; 7] = [
        "GetAltitude",
        "SetAltitude",
        "GetCellAltitude",
        "SetCellAltitude",
        "GetSeaLevel",
        "SetSeaLevel",
        "ApplyTerrainBrush",
    ];

    /// The cheat commands added by Init (`GetAltitude` through `ApplyTerrainBrush`), unregistered in this order.
    pub const COMMANDS: [u32; 7] =
        [0x0c4a_6af0, 0x0c4a_6af1, 0x0c4a_6af2, 0x0c4a_6af3, 0x0c4a_6af4, 0x0c4a_6af5, 0x0c4a_6af6];

    /// Fetches the animation tick manager from the framework's system service.
    fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
        ::av_api::services::ctx().try_animation_tick_manager()
    }

    /// Shuts down the 3D view held by the terrain.
    fn view3d_shutdown(view: &RefCell<crate::terrain_view3_d::TerrainView3D>) {
        view.borrow_mut().shutdown();
    }

    impl MessageTarget2Interface for Terrain {
        // as_unknown: the default. There is no self handle from which to hand out the Object `Rc` in `&self`.
        // Handles messages. The erosion message runs DoErosion(GetData1, false), then RedisplayTerrain(1, 1, the whole terrain, 1). The post-city-init message runs `DoPostCityInit`. The animation tick message runs DoAnimationTick(GetData2). The reconcile-edges message reconciles the edges and is posted to itself again while the window manager is modal. The new-zoom message (*GetVoid2) reassigns the surface textures. The seven command ids (`GetAltitude`, `SetAltitude`, `GetAltitudeAtVertex`, SetAltitude(rect), `GetSeaLevel`, `SetSeaLevel`, `ApplyTerrainBrush`) go through [`Self::do_command`]. Always true.
        fn do_message(&self, msg: &MessageRef) -> bool {
            match_msg!(msg {
                msgs::Erosion(m) => {
                    self.do_erosion(m.data1, false);
                    let r = GridRect { x1: 0, y1: 0, x2: self.cell_count_x.get(), y2: self.cell_count_z.get() };
                    self.redisplay_terrain_rect(true, true, &r, 1);
                }
                msg::CityPostInit(_) => <Self as av_iface::TerrainInterface>::do_post_city_init(self),
                // GetData2: the elapsed milliseconds (not in the catalog's payload yet)
                msg::AnimationTick(_) => self.do_animation_tick(msg.get_data(2).trunc::<u32>()),
                msgs::ReconcileEdges(_) => {
                    if let Some(wm) = av_win::services::wm() {
                        if wm.is_modal() {
                            if let Some(me) = self.target() {
                                self.post_message_to_target(0x2a61_2643, &me);
                            }
                        } else {
                            self.reconcile_edges_with_neighboring_cities(false, true, true);
                        }
                    }
                }
                msg::ViewChanged(_) => {
                    // The new zoom, read from the camera message data (see camera_control.rs
                    // view_message).
                    let p = msg.get_data(2) as *const i32;
                    // SAFETY: the sender passes a pointer into itself, which stays alive for the message send.
                    let zoom = unsafe { *p };
                    if zoom != self.brush_index.get() {
                        self.brush_index.set(zoom);
                        let mut r = GridRect { x1: 0, y1: 0, x2: self.cell_count_x.get(), y2: self.cell_count_z.get() };
                        self.assign_surface_textures_and_colors(&mut r);
                    }
                }
                msg::GraphsView(_) | msg::TemperatureCycle(_) => {}
                _ => {
                    // Ids below the first command id are not commands. The rest are dispatched through a jump table.
                    let t = msg.get_type();
                    if t >= msgs::GetAltitudeCommand::ID
                        && let Some(c) = av_iface::sl::command_message_face(msg) {
                            self.do_command(t, &*c.command_parameters(), &*c.command_output());
                        }
                }
            });
            true
        }
    }

    impl Terrain {
        /// The command cases: `p` is `GetVoid1` and `out` is `GetVoid2`. A failure sets status 2 on `out` via `SetStatusParameterValue`. A success returns without a status, except `ApplyTerrainBrush`, which sets 2 first and 0 when `ApplyBrush` succeeds.
        /// Known bug: SetAltitude(x, z, h) passes `(int)(x / 16)` as both vertex coordinates.
        fn do_command(
            &self,
            t: u32,
            p: &dyn av_iface::CommandParameterSetInterface,
            out: &dyn av_iface::CommandParameterSetInterface,
        ) {
            use ::av_lib::property::VariantCom;
            let param = |i: u32| p.index(i).expect("cGZCommandParameterSet::operator[] (never null)");
            let status = match t {
                0x0c4a_6af0 => {
                    let x = param(0).get_val_float32_2();
                    let z = param(1).get_val_float32_2();
                    if self.location_is_in_bounds(x, z) {
                        out.set_parameter(0, &VariantCom::from_float32(self.get_altitude(x, z)));
                        return;
                    }
                    2
                }
                0x0c4a_6af4 => {
                    out.set_parameter(0, &VariantCom::from_float32(self.get_sea_level()));
                    return;
                }
                0x0c4a_6af2 => {
                    let x = param(0).get_val_uint32_2();
                    let z = param(1).get_val_uint32_2();
                    if self.vert_count_x.get() > x && self.vert_count_z.get() > z {
                        out.set_parameter(
                            0,
                            &VariantCom::from_float32(self.get_altitude_at_vertex(x.cast_signed(), z.cast_signed())),
                        );
                        return;
                    }
                    2
                }
                0x0c4a_6af3 => {
                    let x1 = param(0).get_val_uint32_2();
                    let y1 = param(1).get_val_uint32_2();
                    let (x2, y2, hi) = if p.get_parameter_count() >= 4 {
                        (param(2).get_val_uint32_2(), param(3).get_val_uint32_2(), 4)
                    } else {
                        (x1, y1, 2)
                    };
                    let (w, h) = (self.vert_count_x.get(), self.vert_count_z.get());
                    if w > x1 && w > x2 && h > y1 && h > y2 {
                        let alt = param(hi).get_val_float32_2();
                        let mut r = GridRect {
                            x1: x1.cast_signed(),
                            y1: y1.cast_signed(),
                            x2: x2.cast_signed(),
                            y2: y2.cast_signed(),
                        };
                        self.set_altitude_rect(&mut r, alt, true, 2);
                        return;
                    }
                    2
                }
                0x0c4a_6af1 => {
                    let x = param(0).get_val_float32_2();
                    let z = param(1).get_val_float32_2();
                    if self.location_is_in_bounds(x, z) {
                        let alt = param(2).get_val_float32_2();
                        let v = (x * 0.0625).trunc_sat::<i32>();
                        self.set_altitude_at_vertex(v, v, alt);
                        return;
                    }
                    2
                }
                0x0c4a_6af5 => {
                    let h = param(0).get_val_float32_2();
                    if self.set_sea_level(h) {
                        return;
                    }
                    2
                }
                0x0c4a_6af6 => {
                    out.set_status_parameter_value(2);
                    if p.get_parameter_count() < 5 {
                        return;
                    }
                    let x1 = param(1).get_val_float32_2();
                    let z1 = param(2).get_val_float32_2();
                    let x2 = param(3).get_val_float32_2();
                    let z2 = param(4).get_val_float32_2();
                    if !self.location_is_in_bounds(x1, z1) || !self.location_is_in_bounds(x2, z2) {
                        return;
                    }
                    let brush = param(0).get_val_uint32_2();
                    let opt = |i: u32| if p.get_parameter(i).is_some() { param(i).get_val_float32_2() } else { 1.0 };
                    let mut bp = av_iface::TerrainBrushParameters {
                        start_x: x1,
                        start_z: z1,
                        x: x2,
                        z: z2,
                        size: -1,
                        amount: 1,
                        ..Default::default()
                    };
                    bp.scale_a = opt(5);
                    bp.scale_b = opt(6);
                    bp.redisplay_flags = 2;
                    bp.altitude = self.get_altitude(x2, z2);
                    if !self.apply_brush(brush, &mut bp) {
                        return;
                    }
                    0
                }
                _ => return,
            };
            out.set_status_parameter_value(status);
        }

        /// The MessageTarget2Interface face (this+8). None once the last `Rc` is gone (the destructor).
        pub(crate) fn target(&self) -> Option<TargetRef> {
            self.me.borrow().upgrade().map(|t| t as TargetRef)
        }

        /// Initialises the terrain. Runs `static_init` once, and shuts down first if already
        /// initialized. Takes the city and surface water services when missing.
        /// Sets grid sizes from the city: cell and vertex counts, world size = cells * 16,
        /// size type, and the max normal terrain height for that size type. The water
        /// proximity factor is kWaterProximityRangeFactor * 64, clamped to 0..255. Resizes
        /// the water proximity rows. Takes the weather and flora simulators when missing,
        /// and the effects manager.
        /// Initialises the triangle grid iterator with 16. Sets sea level to kSeaLevel and
        /// the eight neighbour offsets. Creates a zeroed vertex array (with its counter at
        /// 0) when there is none. Creates the two normal rows at 2 * `CellCountX`. Calls
        ///    `InitBrushParameters`. Creates the float array when missing.
        ///    Registers 10 message notifications and the 7 cheat commands. Adds the agent
        ///    (6, "cSTETerrain", 2) to the simulator when its slot is null. Registers the
        ///    animation tick manager at priority 0xc0.
        /// When nothing was loaded, initialises surface water and then creates it. Always true.
        ///    Unlike the original game, the concrete surface water is held directly, so the
        ///    surface water service is reached through `dyn Any`. A surface water that is not
        ///    this port's own stays out of the field, though its Init still runs through the
        ///    interface. The float array is zeroed here, not left uninitialised.
        pub fn init(&self) -> bool {
            if !super::r_o0_19d::read_statics_19d().sb_inited {
                Self::static_init();
            }
            if self.initialized.get() {
                self.shutdown();
            }
            self.initialized.set(true);
            if self.city.borrow().is_none() {
                *self.city.borrow_mut() = ctx().try_city();
            }
            let sw_iface = ctx().try_surface_water();
            if self.surface_water.borrow().is_none() {
                let sw = sw_iface.clone().expect("SL::spSurfaceWater (the original AddRefs it unchecked)");
                *self.surface_water.borrow_mut() = SurfaceWater::concrete(&sw);
            }
            let city = self.city.borrow().clone().expect("cSTETerrain+0x28 (SL::spCity)");
            let cx = city.cell_count_x().cast_unsigned();
            self.cell_count_x.set(cx.cast_signed());
            let cz = city.cell_count_z().cast_unsigned();
            self.cell_count_z.set(cz.cast_signed());
            self.last_cell_x.set(cx.wrapping_sub(1));
            self.last_cell_z.set(cz.wrapping_sub(1));
            let vx = cx.wrapping_add(1);
            self.vert_count_x.set(vx);
            let vz = cz.wrapping_add(1);
            self.vert_count_z.set(vz);
            self.vertex_count.set(vx.wrapping_mul(vz));
            // A giant city: the texture family grids must cover its larger vertex count.
            Self::ensure_texture_family_grids(vx.max(vz));
            self.double_cell_count_x.set(cx << 1);
            self.double_cell_count_x_minus_1.set(((cx << 1).cast_signed()).wrapping_sub(1));
            self.terrain_rect.set(GridRect { x1: 0, y1: 0, x2: cx.cast_signed(), y2: cz.cast_signed() });
            self.world_size_x.set(cx.to_f32_lossy() * 16.0);
            self.world_size_z.set(cz.to_f32_lossy() * 16.0);
            let size_type = city.get_city_size_type();
            self.city_size_type.set(size_type);
            let h = with_statics(|s| {
                // A giant city (size type 3) uses the large city's height limit.
                let heights = &s.max_normal_terrain_height;
                let last = heights.len().checked_sub(1)?;
                Some(heights[i64::from(size_type).wrap::<usize>().min(last)])
            });
            // Without the tuning exemplar (no game data: the compiled-in tunables) there is no limit to take; the
            // value keeps what it holds.
            if let Some(h) = h {
                self.misc_terrain_value.set(h);
            }
            let rs = super::r_o0_19d::read_statics_19d();
            // cvttss2si, then 0 when <= 0 and 255 when > 255.
            let v = (rs.k_water_proximity_range_factor * 64.0).trunc_sat::<i32>();
            self.water_proximity_range.set(if v > 255 {
                255
            } else if v <= 0 {
                0
            } else {
                v.trunc::<u8>()
            });
            {
                let mut rows = self.water_proximity.borrow_mut();
                rows.resize(vz as usize, Vec::new());
                for r in rows.iter_mut() {
                    r.resize(vx as usize, 0);
                }
            }
            if self.weather_sim.borrow().is_none() {
                *self.weather_sim.borrow_mut() = city.get_weather_simulator();
            }
            if self.flora_sim.borrow().is_none() {
                *self.flora_sim.borrow_mut() = city.get_flora_simulator();
            }
            // Overwritten without releasing the old one (the original leaks it on a re-Init).
            *self.effects_manager.borrow_mut() = city.get_effects_manager();
            // Initialises the triangle grid iterator with 16.
            self.triangle_grid_iterator.set([1, 16]);
            self.sea_level.set(rs.k_sea_level);
            let w = vx.cast_signed();
            self.neighbor_offsets.set([
                -1,
                !w,
                w.wrapping_neg(),
                1i32.wrapping_sub(w),
                1,
                w.wrapping_add(1),
                w,
                w.wrapping_sub(1),
            ]);
            if self.vertices.borrow().is_empty() {
                *self.vertices.borrow_mut() = vec![TVertex::default(); self.vertex_count.get() as usize];
                self.min_height.set(0.0);
                self.max_height.set(0.0);
            }
            self.normals_a.borrow_mut().resize((cx << 1) as usize, Vector3::default());
            self.normals_b.borrow_mut().resize((cx << 1) as usize, Vector3::default());
            self.init_brush_parameters();
            if self.water_levels_temp.borrow().is_empty() {
                *self.water_levels_temp.borrow_mut() = vec![0.0; self.vertex_count.get() as usize];
            }
            let target = self.target();
            if let (Some(ms2), Some(t)) = (ms2(), target.as_ref()) {
                INIT_NOTIFICATIONS.add(&*ms2, t);
            }
            let cs = ::av_api::services::ctx().try_command_server_service();
            if let Some(cs) = cs.as_ref() {
                for (id, name) in COMMANDS.iter().zip(COMMAND_NAMES) {
                    cs.register_command(*id, name, None);
                }
            }
            if self.simulator.borrow().is_none() {
                let sim = ctx().simulator();
                *self.simulator.borrow_mut() = Some(sim.clone());
                sim.add_agent(target.as_ref(), 6, &EngineString::from_str("cSTETerrain"), 2);
            }
            if let (Some(atm), Some(t)) = (sl_atm(), target.as_ref()) {
                atm.add_tickable_object(Some(t), TICK_PRIORITY);
            }
            if !self.loaded.get() {
                sw_iface.expect("cSTETerrain+0x38").init();
                self.create();
            }
            drop(cs);
            true
        }

        /// Only runs when initialized. Leaves the animation tick manager (priority 0xc0) and the
        /// simulator, removes the 11 message notifications and the 7 commands, releases the six
        /// remaining service handles, and releases the view after its Shutdown. Then releases the
        /// surface water and city services, and frees the float and vertex arrays. Always true.
        /// Unlike the original game, from the destructor the `Rc` is already dead and there is no
        /// self handle to pass. Calls that need the target (ATM, simulator, message notifications)
        /// are skipped. Whoever holds the target holds it weakly and sees it gone.
        pub fn shutdown(&self) -> bool {
            if !self.initialized.get() {
                return true;
            }
            self.initialized.set(false);
            let target = self.target();
            if let (Some(atm), Some(t)) = (sl_atm(), target.as_ref()) {
                atm.remove_tickable_object(Some(t), TICK_PRIORITY);
            }
            let sim = self.simulator.borrow_mut().take();
            if let Some(sim) = sim {
                if let Some(t) = target.as_ref() {
                    sim.remove_agent_by_target(Some(t));
                }
                drop(sim);
            }
            if let (Some(ms2), Some(t)) = (ms2(), target.as_ref()) {
                SHUTDOWN_NOTIFICATIONS.remove(&*ms2, t);
            }
            // SysServPtr<CommandServerInterface, 0xcb90253a, 0xeb903a32> over GetFramework():
            // no framework or no service, nothing to unregister.
            let cs = ::av_api::services::ctx().try_command_server_service();
            if let Some(cs) = cs.as_ref() {
                for id in COMMANDS {
                    cs.unregister_command(id);
                }
            }
            drop(self.effects_manager.borrow_mut().take());
            drop(self.flora_sim.borrow_mut().take());
            drop(self.weather_sim.borrow_mut().take());
            drop(self.overlay_manager.borrow_mut().take());
            drop(self.water_wave.borrow_mut().take());
            drop(self.water_ripple.borrow_mut().take());
            let view = self.terrain_view.borrow().clone();
            if let Some(view) = view {
                view3d_shutdown(&view);
                drop(view);
                drop(self.terrain_view.borrow_mut().take());
                drop(self.terrain_view_com.borrow_mut().take());
                self.view_initialized.set(0);
            }
            drop(self.surface_water.borrow_mut().take());
            drop(self.city.borrow_mut().take());
            *self.water_levels_temp.borrow_mut() = Vec::new();
            *self.vertices.borrow_mut() = Vec::new();
            drop(cs);
            true
        }
    }

    impl Drop for Terrain {
        /// Shuts down if still initialized. The decal map, the ash region list, the vector of vectors
        /// and the remaining vectors are released by their own drops afterwards.
        /// Unlike the original game, a terrain destroyed without being initialised has its pointer
        /// members freed by the drop here, rather than leaked.
        fn drop(&mut self) {
            if self.initialized.get() {
                self.shutdown();
            }
        }
    }
}

// ================================================================================================
// Terrain (sheet R-O1-06a): erosion, surface cover, creation, ticks, cell flags, redisplay.
// ================================================================================================

/// The new-city specification that Create reads: the av_iface struct.
pub type NewCitySpecification = av_iface::NewCitySpec;

/// `DoWaterErosion`'s function static kOneByRoot2 (guarded init, 0.70710677f).
const K_ONE_BY_ROOT2: f32 = 0.707_106_77;

/// Union of two rectangles: the minimum of the first corners and the maximum of the second.
fn union_rect_i(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    GridRect { x1: a.x1.min(b.x1), y1: a.y1.min(b.y1), x2: a.x2.max(b.x2), y2: a.y2.max(b.y2) }
}

impl Terrain {
    /// The rectangle grown by one and clamped to {0, 0, right edge, bottom edge}, inlined by
    /// `DoWaterErosion` and `RedisplayTerrain` (each side compared before the change:
    /// `y1 <= 0`, `x2 >= right edge`).
    fn pad_one_clamped(&self, r: &GridRect<i32>) -> GridRect<i32> {
        let mut o = GridRect {
            x1: r.x1.wrapping_sub(1),
            y1: r.y1.wrapping_sub(1),
            x2: r.x2.wrapping_add(1),
            y2: r.y2.wrapping_add(1),
        };
        if r.y1 <= 0 {
            o.y1 = 0;
        }
        if r.x1 <= 0 {
            o.x1 = 0;
        }
        if r.x2 >= self.cell_count_x.get() {
            o.x2 = self.cell_count_x.get();
        }
        if r.y2 >= self.cell_count_z.get() {
            o.y2 = self.cell_count_z.get();
        }
        o
    }

    /// The terrain view. The original calls through it without checking it when the field
    /// after it is set.
    fn view(&self) -> Rc<RefCell<crate::terrain_view3_d::TerrainView3D>> {
        self.terrain_view.borrow().clone().expect("cSTETerrain+0x110 (cSTETerrainView3D)")
    }

    /// Fills the rectangle with water up to sea level minus 15, with no sediment. Then, `steps` times: rains `altitude * kRainFallFactor` on vertices above that level, and moves each vertex's water to its lowest neighbour (`GetNeighborWithLowestWaterLevel`). Border vertices drain off the map.
    /// Erodes the slope with a rate that ramps between kMinHydrErosionRate and kMaxHydrErosionRate across kHydrErosionRateRampBegin/End. Diagonals are scaled by kOneByRoot2. Sediment is carried up to kMaxSedimentPerUnitWater per unit of water, and kHydrDepositRate of what is left is deposited. Locked vertices (flag 0x4000) keep their altitude.
    /// Ends with `ResetWaterToSeaLevel` over the rectangle grown by one.
    pub fn do_water_erosion(&self, r: &GridRect<i32>, steps: i32) {
        let rs = read_statics_19d();
        let sea_floor = self.sea_level.get() + -15.0f32;
        let rate_span = rs.k_max_hydr_erosion_rate - rs.k_min_hydr_erosion_rate;
        let ramp_span = rs.k_hydr_erosion_rate_ramp_end - rs.k_hydr_erosion_rate_ramp_begin;
        let sw = self.water();
        let w = self.vert_count_x.get().cast_signed();
        // (x + f50 * z) as int, sign-extended, times 36.
        let idx = |x: i32, z: i32| i64::from(x.wrapping_add(w.wrapping_mul(z))).wrap::<usize>();
        // The rectangle loops of the original: z in y1..=y2, x in x1..=x2 (the bounds re-read).
        let each = |f: &mut dyn FnMut(i32, i32)| {
            let mut z = r.y1;
            if z > r.y2 {
                return;
            }
            loop {
                if r.x1 <= r.x2 {
                    let mut x = r.x1;
                    loop {
                        f(x, z);
                        let more = x < r.x2;
                        x = x.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = z < r.y2;
                z = z.wrapping_add(1);
                if !more {
                    break;
                }
            }
        };
        each(&mut |x, z| {
            let i = idx(x, z);
            let alt = self.vertices.borrow()[i].altitude;
            let mut wt = sw.water.borrow_mut();
            wt[i].depth = if alt < sea_floor { sea_floor - alt } else { 0.0 };
            wt[i].sediment = 0.0;
        });
        let rate_ratio = rate_span / ramp_span;
        let mut s = 0;
        while s < steps {
            each(&mut |x, z| {
                let i = idx(x, z);
                let alt = self.vertices.borrow()[i].altitude;
                if alt > sea_floor {
                    let mut wt = sw.water.borrow_mut();
                    wt[i].depth += alt * rs.k_rain_fall_factor;
                }
            });
            each(&mut |x, z| {
                let i = idx(x, z);
                let mut water_depth = sw.water.borrow()[i].depth;
                if 0.0 >= water_depth {
                    return;
                }
                let ground_alt = self.vertices.borrow()[i].altitude;
                if sea_floor > ground_alt {
                    sw.water.borrow_mut()[i].depth = sea_floor - ground_alt;
                    return;
                }
                let (j, dir, sediment) = if x != r.x2 && z != r.y1 && z != r.y2 && x != r.x1 {
                    let dir = self.get_neighbor_with_lowest_water_level(idx(x, z).trunc::<i32>());
                    if dir < 0 {
                        return;
                    }
                    let j = i64::from(
                        (idx(x, z).trunc::<i32>()).wrapping_add(self.neighbor_offsets.get()[dir.wrap::<usize>()]),
                    )
                    .wrap::<usize>();
                    let sediment = sw.water.borrow()[i].depth;
                    let (nd, na) = (sw.water.borrow()[j].depth, self.vertices.borrow()[j].altitude);
                    let capacity = ((sediment + ground_alt) - (nd + na)) * 0.5;
                    water_depth = if sediment < capacity { sediment } else { capacity };
                    (Some(j), dir, sediment)
                } else {
                    (None, 0, water_depth)
                };
                // L1007338d1
                if !(water_depth > 0.0) {
                    return;
                }
                let mut sediment = sediment;
                let mut moved = rs.k_max_sediment_per_unit_water * water_depth;
                let erode_amt = sw.water.borrow()[i].sediment;
                if erode_amt > moved {
                    sw.water.borrow_mut()[i].sediment = erode_amt - moved;
                } else {
                    let drop_amt = match j {
                        None => 0.0,
                        Some(j) => {
                            let d = ground_alt - self.vertices.borrow()[j].altitude;
                            if dir & 1 != 0 { d * K_ONE_BY_ROOT2 } else { d }
                        }
                    };
                    let begin = rs.k_hydr_erosion_rate_ramp_begin;
                    let ramp_t = if begin >= drop_amt {
                        rs.k_min_hydr_erosion_rate
                    } else if drop_amt >= rs.k_hydr_erosion_rate_ramp_end {
                        rs.k_max_hydr_erosion_rate
                    } else {
                        (drop_amt - begin) * rate_ratio + rs.k_min_hydr_erosion_rate
                    };
                    if self.vertices.borrow()[i].flags & 0x4000 == 0 {
                        let rate = (moved - erode_amt) * ramp_t;
                        self.vertices.borrow_mut()[i].altitude = ground_alt - rate;
                        let mut wt = sw.water.borrow_mut();
                        moved = rate + wt[i].sediment;
                        sediment = wt[i].depth;
                        wt[i].sediment = 0.0;
                    } else {
                        moved = 0.0;
                    }
                }
                let mut slope = sediment - water_depth;
                sw.water.borrow_mut()[i].depth = slope;
                if let Some(j) = j
                    && self.vertices.borrow()[j].altitude > sea_floor
                {
                    let mut wt = sw.water.borrow_mut();
                    wt[j].depth += water_depth;
                    wt[j].sediment += moved;
                    slope = wt[i].depth;
                }
                if 0.0 >= slope {
                    sw.water.borrow_mut()[i].sediment = 0.0;
                } else {
                    let net_out = sw.water.borrow()[i].sediment;
                    if net_out > 0.0 && self.vertices.borrow()[i].flags & 0x4000 == 0 {
                        let net_in = net_out * rs.k_hydr_deposit_rate;
                        let mut v = self.vertices.borrow_mut();
                        v[i].altitude += net_in;
                        let mut wt = sw.water.borrow_mut();
                        wt[i].sediment -= net_in;
                    }
                }
            });
            s += 1;
        }
        sw.reset_water_to_sea_level(&self.pad_one_clamped(r));
    }

    /// The rectangle is the cell under the brush (x/16 and z/16, truncated) padded by `size / 2`. Then `(int)strength` times `DoWaterErosion`, using kNumFlowStepsPerWaterErosionBrushApplication[level].
    pub fn apply_water_erosion_brush(&self, ctx: &mut TBrushContext, size: i32, r: &mut GridRect<i32>) {
        let x = f2i(ctx.center_x * 0.0625);
        let z = f2i(0.0625 * ctx.center_y);
        r.x2 = x;
        r.x1 = x;
        r.y2 = z;
        r.y1 = z;
        self.pad_rectangle(r, size / 2);
        let mut n = f2i(ctx.strength);
        while n > 0 {
            let steps =
                with_statics(|s| s.num_flow_steps_per_water_erosion_brush_application[ctx.brush_level.wrap::<usize>()]);
            self.do_water_erosion(r, steps.cast_signed());
            n -= 1;
        }
    }

    /// Kind 0 runs water erosion over the whole terrain. The region screen's counts are used when `region` is set, otherwise the terrain's own counts. Then DoWindErosion(kNumSmoothingIterationsAfterWaterErosion) runs.
    /// Kind 1 runs DoWindErosion(kNumWindErosionIterationsPerUserClick). Any other kind does nothing.
    pub fn do_erosion(&self, kind: u32, region: bool) {
        let rs = read_statics_19d();
        let passes = if kind == 0 {
            // The region screen's erosion tunables (kNumWaterErosionIterationsPerPlayerClick, kNumFlowStepsForGlobalWaterErosion, kNumSmoothingIterationsAfterWaterErosion) are zero until its ReadTunableValues runs.
            let [region_iterations, region_steps, region_smoothing] = av_api::ui_api::region_screen_statics().erosion;
            let smooth = if region {
                region_smoothing.cast_signed()
            } else {
                rs.k_num_smoothing_iterations_after_water_erosion.cast_signed()
            };
            let n = if region {
                region_iterations.cast_signed()
            } else {
                rs.k_num_water_erosion_iterations_per_player_click
            };
            let steps = if region { region_steps.cast_signed() } else { rs.k_num_flow_steps_for_global_water_erosion };
            let mut i = 0i32;
            while i != n {
                self.do_water_erosion(&self.terrain_rect.get(), steps);
                i = i.wrapping_add(1);
            }
            smooth
        } else if kind == 1 {
            rs.k_num_wind_erosion_iterations_per_user_click
        } else {
            return;
        };
        self.do_wind_erosion(passes);
    }

    /// Chooses the surface cover for every vertex in the rectangle. The view gets the terrain type
    /// and the textures for the current zoom. The rectangle is grown by the zoom's max surface
    /// texture spread (clamped to the cells) and walked vertex by vertex.
    /// Water deeper than the maximum water depth for the deep sea bed texture is skipped. A low cliff
    /// gets the low cliff texture id for its type at 50. Otherwise the cover id is 19 (+1 above the
    /// minimum water depth for the deep sea bed texture) on water, or the beach texture id for its
    /// type on a beach (water proximity <= the maximum beach width and altitude <= sea level + the
    /// maximum beach altitude; inside the rectangle it is laid at 1). Land otherwise uses the surface
    /// cover map for its type at [row * 16 + weather slot 19 (moisture type at (16x, 16z))], with row
    /// 31 - temperature.
    /// The texture is `(family member % binding count) << 12 | id`. The surface cover texture entry of
    /// the id spreads it over its square of the spread (inside the rectangle), on the same kind of
    /// vertex (water or land). The weight is curve(16 * distance) * entry + 0, where the squared
    /// distance is under (last x)^2 / 256.
    /// A terrain type beyond the length of the tables (one element per table) selects texture 0.
    /// The moisture type (0 to 15) the surface cover reads at a world position: the weather simulator's. A
    /// render-only terrain has no weather simulator and reads the moisture its records carry, or 0 everywhere.
    fn moisture_lookup(&self) -> Box<dyn Fn(f32, f32) -> i32> {
        match self.weather_sim.borrow().clone() {
            Some(weather) => Box::new(move |x, z| weather.get_moisture_type(x, z)),
            None if self.render_only.get() => match self.render_moisture.borrow().clone() {
                Some(m) => Box::new(move |x, z| m(x, z)),
                None => Box::new(|_, _| 0),
            },
            None => panic!("the open city's terrain reads moisture from its weather simulator, and has none"),
        }
    }

    pub fn decide_surface_cover(&self, r: &GridRect<i32>) {
        self.decide_surface_cover_split(r, CoverSplit::Auto);
    }

    /// [`Self::decide_surface_cover`] with the thread split chosen by `split` (tests compare the splits). True when
    /// the vertex loop ran in row bands.
    fn decide_surface_cover_split(&self, r: &GridRect<i32>, split: CoverSplit) -> bool {
        use crate::terrain_view3_d as view;
        let ty = self.terrain_type.get();
        let misc = MISC_TEX_RES_IDS.with(std::cell::Cell::get);
        let low_cliff = misc.get(1 + i64::from(ty).wrap::<usize>()).copied().unwrap_or(0);
        let rs = read_statics_19d();
        let tu = tunables();
        let beach_alt = self.sea_level.get() + rs.k_max_beach_altitude;
        let max_h = tu.max_terrain_height;
        let trf = rs.k_temperature_range_factor;
        view::with_view_statics(|s| {
            view::change_terrain_type(s, ty);
            view::set_up_textures_for_current_terrain_type_and_zoom(s, self.brush_index.get());
        });
        let fdc = i64::from(self.brush_index.get()).wrap::<usize>();
        let spread = rs.sn_max_surface_texture_spread[fdc].cast_signed();
        let (cx, cz) = (self.cell_count_x.get(), self.cell_count_z.get());
        let mut x2 = r.x2.wrapping_add(spread);
        let mut z2 = r.y2.wrapping_add(spread);
        let z1 = r.y1.wrapping_sub(spread).max(0);
        let x1 = r.x1.wrapping_sub(spread).max(0);
        if x2 > cx {
            x2 = cx;
        }
        if z2 > cz {
            z2 = cz;
        }
        if z1 > z2 {
            return false;
        }
        let temp_range = (max_h - beach_alt) * trf;
        let sw = self.water();
        let w = self.vert_count_x.get();
        let mbw = tu.max_beach_width.trunc::<u8>();
        let moisture = self.moisture_lookup();
        let map_base = i64::from(ty).wrap::<usize>() * 0x200;
        // This exists only in Avenue: a large pass (a whole-map re-texture at a zoom change) is split into row bands
        // across the job pool, with the same bytes as the loop below (`decide_surface_cover_in_bands`).
        let bands = match split {
            CoverSplit::Auto => {
                let sources = i64::from(x2 - x1 + 1).max(0) * i64::from(z2 - z1 + 1);
                Some(cover_threads(sources.wrap::<usize>())).filter(|&n| n > 1)
            }
            CoverSplit::Sequential => None,
            CoverSplit::Bands(n) => Some(n),
        };
        if let Some(bands) = bands {
            let params = CoverParams {
                r: *r,
                x1,
                x2,
                z1,
                z2,
                cx,
                cz,
                w,
                fdc,
                spread,
                beach_alt,
                temp_range,
                sea_level: self.sea_level.get(),
                max_deep: rs.k_max_water_depth_for_deep_sea_bed_texture,
                min_deep: rs.k_min_water_depth_for_deep_sea_bed_texture,
                low_cliff,
                beach_id: i64::from(misc.get(2 + i64::from(ty).wrap::<usize>()).copied().unwrap_or(0).cast_signed()),
                mbw,
                map_base,
            };
            if self.decide_surface_cover_in_bands(bands, &params, &sw, &*moisture) {
                return true;
            }
        }
        // Port plumbing: the entries the vertex loop reads, prepared once per call (the original
        // reads them in place; the port's sSurfaceCoverTextures sits behind a thread-local).
        let mut cache = SurfaceCoverCache::default();
        let mut z = i64::from(z1);
        loop {
            if x1 <= x2 {
                let zf = (z.trunc::<i32>()).to_f32_lossy() * 16.0;
                let mut idx = i64::from((w.cast_signed()).wrapping_mul(z.trunc::<i32>()).wrapping_add(x1));
                let mut x = i64::from(x1);
                loop {
                    self.decide_vertex_cover(
                        r, x, z, idx, zf, beach_alt, temp_range, low_cliff, mbw, map_base, &sw, &*moisture, &mut cache,
                    );
                    idx += 1;
                    let more = x < i64::from(x2);
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = z < i64::from(z2);
            z += 1;
            if !more {
                break;
            }
        }
        false
    }

    /// The body of the vertex loop for vertex `idx` at (x, z).
    #[allow(clippy::too_many_arguments)]
    fn decide_vertex_cover(
        &self,
        r: &GridRect<i32>,
        x: i64,
        z: i64,
        idx: i64,
        zf: f32,
        beach_alt: f32,
        temp_range: f32,
        low_cliff: u32,
        mbw: u8,
        map_base: usize,
        sw: &SurfaceWater,
        moisture: &dyn Fn(f32, f32) -> i32,
        cache: &mut SurfaceCoverCache,
    ) {
        let rs = read_statics_19d();
        let fdc = i64::from(self.brush_index.get()).wrap::<usize>();
        let depth = sw.water.borrow()[idx.wrap::<usize>()].depth;
        if depth > rs.k_max_water_depth_for_deep_sea_bed_texture {
            return;
        }
        let vert = self.vertices.borrow()[idx.wrap::<usize>()];
        if vert.flags & 8 != 0 {
            self.add_land_type_at_vertex(idx.trunc::<u32>(), low_cliff.trunc::<u16>(), 50.0);
            return;
        }
        let id: i64;
        let tex: u32;
        let (on_water, on_land);
        if depth > 0.0 {
            // ucomiss kMin; adc $0: CF when below (or unordered).
            id = 19 + i64::from(depth < rs.k_min_water_depth_for_deep_sea_bed_texture);
            tex = self.surface_family_member_cached(idx.trunc::<u32>(), fdc, id, cache) | id.trunc::<u32>();
            on_water = true;
            on_land = false;
        } else {
            let bw = self.water_proximity.borrow()[z.wrap::<usize>()][x.wrap::<usize>()];
            let alt = vert.altitude;
            if bw <= mbw && beach_alt >= alt {
                let ty = self.terrain_type.get();
                id = i64::from(
                    MISC_TEX_RES_IDS
                        .with(std::cell::Cell::get)
                        .get(2 + i64::from(ty).wrap::<usize>())
                        .copied()
                        .unwrap_or(0)
                        .cast_signed(),
                );
                tex = self
                    .surface_family_member_cached(idx.trunc::<u32>(), fdc, id, cache)
                    .wrapping_add(id.trunc::<u32>());
                if x >= i64::from(r.x1) && z >= i64::from(r.y1) && x <= i64::from(r.x2) && z <= i64::from(r.y2) {
                    self.add_land_type_at_vertex(idx.trunc::<u32>(), tex.trunc::<u16>(), 1.0);
                }
                on_water = true;
                on_land = true;
            } else {
                let xf = (x.trunc::<i32>()).to_f32_lossy() * 16.0;
                let row = if beach_alt >= alt {
                    31
                } else {
                    let t = (alt - self.sea_level.get()) / temp_range * 30.0;
                    let c = lerp_cell(t).cast_signed();
                    let row = 31i32.wrapping_sub(c);
                    if row < 0 {
                        0
                    } else if c < 0 {
                        31
                    } else {
                        row
                    }
                };
                let col = moisture(xf, zf);
                let k = i64::from((row << 4).wrapping_add(col));
                id = i64::from(
                    with_surface_cover_map(|m| m[(map_base.wrap::<i64>() + k).wrap::<usize>()]).cast_signed(),
                );
                tex = self
                    .surface_family_member_cached(idx.trunc::<u32>(), fdc, id, cache)
                    .wrapping_add(id.trunc::<u32>());
                on_water = false;
                on_land = true;
            }
        }
        let key = id.trunc::<u32>();
        let info = cache
            .entries
            .entry(key)
            .or_insert_with(|| {
                with_statics(|s| {
                    s.surface_cover_textures.get(&key).map(|info| std::rc::Rc::new(SurfaceCoverPrep::new(info, fdc)))
                })
            })
            .clone();
        let Some(info) = info else { return };
        let (cx, cz) = (self.cell_count_x.get(), self.cell_count_z.get());
        let rad = info.spread;
        let (xi, zi) = (x.trunc::<i32>(), z.trunc::<i32>());
        let x2 = rad.wrapping_add(xi);
        let z2 = rad.wrapping_add(zi);
        let sq = GridRect {
            x1: xi.wrapping_sub(rad).max(0),
            y1: zi.wrapping_sub(rad).max(0),
            x2: if x2.cast_unsigned() > cx.cast_unsigned() { cx } else { x2 },
            y2: if z2.cast_unsigned() > cz.cast_unsigned() { cz } else { z2 },
        };
        let mut l = GridRect::default();
        if !l.intersect_rect(&sq, r) || l.y1 > l.y2 {
            return;
        }
        let last = info.last_x;
        let max_d2 = last * last * 0.00390625;
        let dx = l.x1.wrapping_sub(xi);
        let dz = l.y1.wrapping_sub(zi);
        let col_inc0 = dx.to_f32_lossy() + dx.to_f32_lossy() + 1.0;
        let mut row_inc = (f64::from(dz.to_f32_lossy()) * 2.0 + 1.0).to_f32_lossy();
        let mut row_d2 = dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz)).to_f32_lossy();
        let w = self.vert_count_x.get().cast_signed();
        let mut row_idx = w.wrapping_mul(l.y1).wrapping_add(l.x1);
        let water = sw.water.borrow();
        let proximity = self.water_proximity.borrow();
        let mut verts = self.vertices.borrow_mut();
        let mut zz = i64::from(l.y1);
        loop {
            if l.x1 <= l.x2 {
                let mut d2 = row_d2;
                let mut inc = col_inc0;
                let mut vi = i64::from(row_idx);
                let mut xx = l.x1;
                loop {
                    let depth = water[vi.wrap::<usize>()].depth;
                    let dry = 0.0 >= depth;
                    if (dry || on_water) && (!dry || on_land) {
                        let alt = verts[vi.wrap::<usize>()].altitude;
                        let go = if beach_alt >= alt {
                            let wide = proximity[zz.wrap::<usize>()][i64::from(xx).wrap::<usize>()] > mbw;
                            max_d2 > d2 && (wide || !dry)
                        } else {
                            max_d2 > d2
                        };
                        if go {
                            let v = info.weight(d2);
                            if v > 0.0 {
                                add_land_type(&mut verts[vi.wrap::<usize>()].land, tex.trunc::<u16>(), v);
                            }
                        }
                    }
                    vi += 1;
                    d2 += inc;
                    inc += 2.0;
                    xx = xx.wrapping_add(1);
                    if xx > l.x2 {
                        break;
                    }
                }
            }
            if zz >= i64::from(l.y2) {
                break;
            }
            row_d2 += row_inc;
            row_inc += 2.0;
            row_idx = row_idx.wrapping_add(w);
            zz += 1;
        }
    }

    /// The texture family member for a vertex: the family-member grid value for its cell, modulo the binding's texture count, shifted left by 12 bits. The cell is `sTextureGridCellCountX[fdc] * (row / grid) + column / grid`, using unsigned division. The binding's texture count is read once per id and call (`cache`).
    fn surface_family_member_cached(&self, idx: u32, fdc: usize, id: i64, cache: &mut SurfaceCoverCache) -> u32 {
        let w = self.vert_count_x.get();
        let (q, rm) = (idx / w, idx % w);
        let fam = with_statics(|s| {
            let g = s.texture_randomization_grid_size[fdc];
            let cell = texture_grid_cell_count_x()[fdc]
                .wrapping_mul((q / g).cast_signed())
                .wrapping_add((rm / g).cast_signed());
            u32::from(s.texture_family_member_for_grid[fdc][i64::from(cell).wrap::<usize>()])
        });
        let count = *cache.binding_counts.entry(id.wrap::<usize>()).or_insert_with(|| {
            crate::terrain_view3_d::with_view_statics(|s| {
                s.terrain_texture_binding[fdc][id.wrap::<usize>()]
                    .as_ref()
                    .expect("sTerrainTextureBinding[zoom][id] (null in the original too)")
                    .textures()
                    .len()
                    .trunc::<u32>()
            })
        });
        (fam % count) << 12
    }

    /// This exists only in Avenue: the vertex loop of [`Self::decide_surface_cover`] split into `bands` bands of
    /// destination rows across the job pool ([`framework::threads`]), writing exactly the bytes the loop writes.
    ///
    /// The loop visits the source vertices row by row and each one adds its texture to the vertices around it
    /// (`add_land_type`, whose result depends on the order of the additions). Band k owns the destination rows
    /// `z_k..z_k+1` and the land of their vertices. It visits, in the loop's order, every source whose splat can
    /// reach those rows (the rows widened by the largest spread), and keeps only the additions that land in them,
    /// with the same weights: the squared distances step through the same values row by row and the band only
    /// skips the rows outside it. So every vertex receives the same additions in the same order as in the loop.
    /// Everything else the loop reads (altitudes, flags, water, proximity, the statics' tables and the moisture)
    /// is read-only during the pass and is gathered on the calling thread first: the statics are thread-locals of
    /// the game thread, and the moisture lookup is not thread-safe, so it is evaluated here for every source that
    /// reads it.
    ///
    /// Returns false, having written nothing, when the pass cannot be split this way (a table missing or out of
    /// range, an unexpected grid layout); the caller then runs the loop.
    fn decide_surface_cover_in_bands(
        &self,
        bands: usize,
        p: &CoverParams,
        sw: &SurfaceWater,
        moisture: &dyn Fn(f32, f32) -> i32,
    ) -> bool {
        if p.x1 > p.x2 {
            // The loop visits no source vertex.
            return true;
        }
        let Some(tables) = CoverTables::capture(p.fdc) else { return false };
        let (Ok(cols), Ok(rows)) = (usize::try_from(p.cx + 1), usize::try_from(p.cz + 1)) else { return false };
        let w = p.w as usize;
        let count = w * rows;
        let water = sw.water.borrow();
        let proximity = self.water_proximity.borrow();
        let exact_layout = p.spread >= 0
            && p.x1 >= 0
            && p.z1 >= 0
            && w == cols
            && water.len() >= count
            && proximity.len() >= rows
            && proximity[..rows].iter().all(|row| row.len() >= cols);
        if !exact_layout {
            return false;
        }
        let alt_flags: Vec<(f32, u16)> = {
            let vertices = self.vertices.borrow();
            if vertices.len() < count {
                return false;
            }
            vertices[..count].iter().map(|v| (v.altitude, v.flags)).collect()
        };
        let (x1, z1) = (p.x1.wrap::<usize>(), p.z1.wrap::<usize>());
        let (x2, z2) = (p.x2.wrap::<usize>(), p.z2.wrap::<usize>());
        let width = x2 - x1 + 1;
        let mut moisture_grid = vec![0; width * (z2 - z1 + 1)];
        for (z, out) in (z1..=z2).zip(moisture_grid.chunks_exact_mut(width)) {
            let zf = z.to_f32_lossy() * 16.0;
            for (x, m) in (x1..=x2).zip(out.iter_mut()) {
                let idx = w * z + x;
                let (alt, flags) = alt_flags[idx];
                let kind = cover_kind(p, water[idx].depth, flags, proximity[z][x], alt);
                if kind == CoverKind::Land {
                    *m = moisture(x.to_f32_lossy() * 16.0, zf);
                }
            }
        }
        let inputs = CoverBandInputs {
            p: *p,
            tables: &tables,
            water: &water,
            proximity: &proximity,
            alt_flags: &alt_flags,
            moisture: &moisture_grid,
            width,
        };
        let mut vertices = self.vertices.borrow_mut();
        let mut rest = &mut vertices[w * z1..w * (z2 + 1)];
        let mut parts = Vec::new();
        for band in framework::threads::split(z2 - z1 + 1, bands) {
            let (part, tail) = std::mem::take(&mut rest).split_at_mut(band.len() * w);
            parts.push(Mutex::new((z1 + band.start..z1 + band.end, part)));
            rest = tail;
        }
        // Each part is one band's own rows; the lock only hands each band its part, no two bands ask for the same.
        framework::threads::bands_with(parts.len(), parts.len(), |range| {
            for part in &parts[range] {
                let mut part = part.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let (rows, verts) = &mut *part;
                inputs.band(rows.clone(), verts);
            }
        });
        true
    }

    /// Assigns surface textures and colours for the rectangle. Computes water proximity values, then pads the rectangle by the max surface texture spread. Updates moisture values and clears the surface textures.
    /// When the view is present, marks its texture spans dirty for rows max(y1 - 1, 0) to min(y2 + 1, grid height). Then decides the surface cover, sprays volcanic ash, and adjusts land type ratios.
    pub fn assign_surface_textures_and_colors(&self, r: &mut GridRect<i32>) {
        self.assign_surface_textures_and_colors_split(r, CoverSplit::Auto);
    }

    /// [`Self::assign_surface_textures_and_colors`] with the surface cover pass split by `split`. True when that
    /// pass ran in row bands.
    fn assign_surface_textures_and_colors_split(&self, r: &mut GridRect<i32>, split: CoverSplit) -> bool {
        self.compute_water_proximity_values(r);
        let spread = read_statics_19d().sn_max_surface_texture_spread[self.brush_index.get().wrap::<usize>()];
        self.pad_rectangle(r, spread.cast_signed());
        self.update_moisture_values(r);
        self.clear_surface_textures(r);
        if self.view_initialized.get() != 0 {
            let first = if r.y1 > 0 { r.y1 - 1 } else { 0 };
            let y_end = (r.y2.cast_unsigned()).wrapping_add(1);
            let max_z = self.last_cell_z.get();
            let last = if y_end > max_z { max_z } else { y_end };
            self.view().borrow().mark_texture_span_info_dirty(first, last.cast_signed());
        }
        let banded = self.decide_surface_cover_split(r, split);
        self.spray_volcanic_ash(r);
        self.adjust_land_type_ratios(r);
        banded
    }

    /// Creates the terrain from the new-city specification of the game app. An obliterated city's segment is loaded via `LoadObliterated`.
    /// With no path and no buffer, the terrain is flat at kDefaultTerrainHeight, or at the region's base terrain height * kImageImportScaleFactor. Otherwise the gray image is loaded (the buffer if any, else the file), then `EnsureMinAllowedHeight`, DoErosion(0, from buffer), `ReconcileEdgesWithNeighboringCities` and `FindMinAndMaxHeights`.
    /// Water returns to sea level in each case. The loaded flag is set to 1, and it returns true.
    pub fn create(&self) -> bool {
        let app = ctx().sc4();
        let spec = app.get_new_city_specification();
        let rect = self.terrain_rect.get();
        let obliterated = spec.obliterated_segment.borrow().clone();
        let terrain_path = spec.terrain_path.borrow().clone();
        let terrain_buffer = spec.terrain_buffer.borrow().clone();
        if let Some(seg) = obliterated.as_ref() {
            self.load_obliterated(Some(seg));
            self.water().reset_water_to_sea_level(&rect);
        } else {
            let from_buffer = match (terrain_path.is_empty(), terrain_buffer.as_ref()) {
                (true, None) => {
                    let mut h = read_statics_19d().k_default_terrain_height;
                    if let Some(region) = app.get_region() {
                        h = region.get_base_terrain_height().to_f32_lossy() * tunables().image_import_scale_factor;
                    }
                    let n = self.vertex_count.get();
                    {
                        let mut v = self.vertices.borrow_mut();
                        for i in 0..n {
                            v[i as usize].altitude = h;
                        }
                    }
                    self.min_height.set(h);
                    self.max_height.set(h);
                    self.water().reset_water_to_sea_level(&rect);
                    None
                }
                (_, Some(buf)) => {
                    self.create_from_gray_scale_image_buffer(&**buf);
                    Some(true)
                }
                (false, None) => {
                    self.create_from_gray_scale_image(&EngineString::from(terrain_path.as_str()));
                    Some(false)
                }
            };
            if let Some(from_buffer) = from_buffer {
                self.ensure_min_allowed_height();
                self.water().reset_water_to_sea_level(&rect);
                self.do_erosion(0, from_buffer);
                self.water().reset_water_to_sea_level(&rect);
                self.reconcile_edges_with_neighboring_cities(false, false, false);
                self.find_min_and_max_heights();
            }
        }
        self.loaded.set(true);
        true
    }

    /// Ages every region by `dt`. A region past kVolcanicAshLifeTime clears its 0x400 vertex property flags and leaves the list. A region whose update timer reaches kVolcanicAshUpdateInterval restarts it.
    /// The union of both kinds of rectangles gets `AssignSurfaceTexturesAndColors`, then RedisplayTerrain(false, false, union, 0).
    pub fn tick_volcanic_ash_regions(&self, dt: u32) {
        if self.volcanic_ash_regions.borrow().is_empty() {
            return;
        }
        let mut u = empty_rect();
        let life = tunables().volcanic_ash_life_time;
        let interval = read_statics_19d().k_volcanic_ash_update_interval;
        let mut k = 0;
        while k < self.volcanic_ash_regions.borrow().len() {
            let mut reg = self.volcanic_ash_regions.borrow()[k];
            reg.age = reg.age.wrapping_add(dt);
            if reg.age < life {
                reg.coverage = reg.coverage.wrapping_add(dt);
                if reg.coverage >= interval {
                    reg.coverage = 0;
                    u = union_rect_i(&u, &reg.rect);
                }
                self.volcanic_ash_regions.borrow_mut()[k] = reg;
                k += 1;
            } else {
                self.volcanic_ash_regions.borrow_mut()[k] = reg;
                u = union_rect_i(&u, &reg.rect);
                self.clear_vertex_property_flags(&reg.rect, 1024);
                self.volcanic_ash_regions.borrow_mut().remove(k);
            }
        }
        if u.x1 > u.x2 || u.y1 > u.y2 {
            return;
        }
        self.assign_surface_textures_and_colors(&mut u);
        self.redisplay_terrain_rect(false, false, &u, 0);
    }

    /// On the second tick with a view, posts a notification message. When the preferences flag (0x4ec) is set, it sends the reconcile message to this terrain instead.
    /// Runs the flood step while flooding, and the volcanic ash tick. Every 10000000 units of accumulated time, when the pending rect is not kEmptyRect, runs `ComputeWaterProximityValues` over the whole terrain.
    pub fn do_animation_tick(&self, dt: u32) {
        if self.terrain_view.borrow().is_some() && self.animation_ticks.get() <= 1 {
            let n = self.animation_ticks.get() + 1;
            self.animation_ticks.set(n);
            if n == 2 {
                // The preferences value at 0x4ec is read without a null test. If it is zero, a plain notification is posted with zero arguments. Otherwise the reconcile message is posted to this terrain.
                let p = ctx().preferences();
                if p.u8_at(0x4ec) != 0 {
                    if let Some(me) = self.target() {
                        self.post_message_to_target(0x2a61_2643, &me);
                    }
                } else {
                    self.post_message_a(0xca63_d517, 0, 0, 0, 0);
                }
            }
        }
        if self.flood_started.get() != 0 {
            self.do_flood_flow_step();
        }
        self.tick_volcanic_ash_regions(dt);
        let t = dt.wrapping_add(self.ticks_since_proximity.get());
        self.ticks_since_proximity.set(t);
        if t < 10_000_000 || self.proximity_rect.get() == empty_rect() {
            return;
        }
        self.compute_water_proximity_values(&self.terrain_rect.get());
    }

    /// Empties the decal map. For a known brush, it posts the brush's scrub sound (event 0x6a452d08) on `SL::spSS` if it has one, and its end sound (event 0xea44e703) if it has one. It then ends the surface-water brush scrub and the long terrain operation.
    pub fn end_brush_scrub(&self, brush: u32, b: u32) {
        if !self.decal_map.borrow().is_empty() {
            self.decal_map.borrow_mut().clear();
        }
        let found =
            with_statics(|s| s.brush_description_map.get(&brush).map(|d| (d.scrub_arg, d.scrub_sound, d.end_sound)));
        if let Some((f0, scrub, end)) = found
            && let Some(ss) = ctx().try_ss()
        {
            if scrub != 0 {
                ss.post_event_data(1_782_913_288, f0, 0, 0, 0);
            }
            if end != 0 {
                ss.post_event_data((-364_570_365i32).cast_unsigned(), end, f0.wrapping_add(1), 0, 0);
            }
        }
        self.water().end_brush_scrub(brush, b);
        self.end_long_terrain_operation();
    }

    /// The cell flag helpers: `flags` of vertex (x, z) of a cell inside the cell counts
    /// `cell_count_x` and `cell_count_z` (unsigned), then SetTriangleIndicesForCell(z, x)
    /// of the view when `view_initialized`.
    fn cell_flags_then_view(&self, x: u32, z: u32, f: impl FnOnce(u16) -> Option<u16>) {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return;
        }
        let i = i64::from(self.vert_count_x.get().wrapping_mul(z).wrapping_add(x).cast_signed()).wrap::<usize>();
        let old = self.vertices.borrow()[i].flags;
        let Some(new) = f(old) else { return };
        self.vertices.borrow_mut()[i].flags = new;
        if self.view_initialized.get() == 0 {
            return;
        }
        self.view().borrow().set_triangle_indices_for_cell(z.cast_signed(), x.cast_signed());
    }

    /// Sets or clears flag 0x1000 of the cell, and updates the view only when the flag actually changed.
    pub fn flip_internal_triangulation(&self, x: u32, z: u32, on: bool) {
        self.cell_flags_then_view(x, z, |v| {
            let n = if on { v | 0x1000 } else { v & 0xefff };
            (n != v).then_some(n)
        });
    }

    /// Sets or clears flag 0x2000 of the cell, in the same way as `flip_internal_triangulation`.
    pub fn flip_external_triangulation(&self, x: u32, z: u32, on: bool) {
        self.cell_flags_then_view(x, z, |v| {
            let n = if on { v | 0x2000 } else { v & 0xdfff };
            (n != v).then_some(n)
        });
    }

    /// Sets or clears flag 0x20 of the cell and always updates the view.
    pub fn hide_even_triangle(&self, x: u32, z: u32, on: bool) {
        self.cell_flags_then_view(x, z, |v| Some(if on { v | 0x20 } else { v & 0xffdf }));
    }

    /// Sets or clears flag 0x40 of the cell and always updates the view.
    pub fn hide_odd_triangle(&self, x: u32, z: u32, on: bool) {
        self.cell_flags_then_view(x, z, |v| Some(if on { v | 0x40 } else { v & 0xffbf }));
    }

    /// Sets or clears flags 0x60 of the cell and always updates the view.
    pub fn hide_terrain_cell(&self, x: u32, z: u32, on: bool) {
        self.cell_flags_then_view(x, z, |v| Some(if on { v | 0x60 } else { v & 0xff9f }));
    }

    /// Applies the cell flags in `f`: bits 0 and 1 hide the triangles (0x20 and 0x40), bit 2 sets 0x200, and bit 3 is passed to `flip_external_triangulation`. The view is updated when one is present. Returns true when the cell's flags changed.
    pub fn set_terrain_cell_flags(&self, x: u32, z: u32, f: u32) -> bool {
        if self.cell_count_x.get().cast_unsigned() <= x || self.cell_count_z.get().cast_unsigned() <= z {
            return false;
        }
        let i = i64::from(self.vert_count_x.get().wrapping_mul(z).wrapping_add(x).cast_signed()).wrap::<usize>();
        let old = u32::from(self.vertices.borrow()[i].flags);
        let new = (f << 5) & 0x60 | (f & 4) << 7 | old & 0xfd9f;
        self.vertices.borrow_mut()[i].flags = new.trunc::<u16>();
        self.flip_external_triangulation(x, z, (f & 8) >> 3 != 0);
        if self.view_initialized.get() != 0 {
            self.view().borrow().set_triangle_indices_for_cell(z.cast_signed(), x.cast_signed());
        }
        u32::from(self.vertices.borrow()[i].flags) != old
    }

    /// Redisplays the terrain over a rectangle, only when a view is present.
    /// If altitudes changed: recomputes the min and max heights, normals and cliffs over the rectangle grown by one, updates the view's lighting rect and the surface textures (or, while accumulating, adds the rectangle to the pending accumulation), and posts message 0x278e3e03.
    /// If water changed, posts message 0x678e1c3a. Always posts message 0x870bd618 with the display altitudes.
    /// The rectangles are packed as `(x1 << 16) + x2` and `(y1 << 16) + y2`.
    /// Always returns true, since the redisplay cannot fail; `ChangeTerrainLevel` passes that result on.
    pub fn redisplay_terrain_rect(&self, altitudes: bool, water: bool, r: &GridRect<i32>, flags: u32) -> bool {
        if self.view_initialized.get() == 0 {
            return true;
        }
        let pack = |a: i32, b: i32| i64::from(a.wrapping_shl(16).wrapping_add(b)).cast_unsigned();
        let mut l88 = *r;
        if altitudes {
            // This exists only in Avenue: inside a giant city's replay an accumulated edit only joins the
            // accumulated rectangle, and stopping the accumulation notifies the union once.
            if self.is_accumulating_texture_updates.get() && giant_replay_defer_terrain() {
                let padded = self.pad_one_clamped(r);
                self.calculate_normals_and_assign_cliff_textures(&padded);
                self.view().borrow_mut().set_lighting_update_rect(Some(r));
                let acc = self.accumulated_texture_rect.get();
                self.accumulated_texture_rect.set(union_rect_i(&acc, r));
                self.accumulated_altitudes_changed.set(true);
                self.accumulated_water_changed.set(self.accumulated_water_changed.get() || water);
                self.accumulated_edit_flags.set(self.accumulated_edit_flags.get() | flags);
                return true;
            }
            self.find_min_and_max_heights();
            let padded = self.pad_one_clamped(r);
            self.calculate_normals_and_assign_cliff_textures(&padded);
            self.view().borrow_mut().set_lighting_update_rect(Some(r));
            if self.is_accumulating_texture_updates.get() {
                let acc = self.accumulated_texture_rect.get();
                self.accumulated_texture_rect.set(union_rect_i(&acc, r));
                l88 = padded;
            } else {
                self.assign_surface_textures_and_colors(&mut l88);
                l88 = union_rect_i(&l88, &padded);
            }
            self.post_message_a(663_642_115, pack(r.x1, r.x2), pack(r.y1, r.y2), 0, u64::from(flags));
        }
        if water {
            self.post_message_a(1_737_387_578, pack(r.x1, r.x2), pack(r.y1, r.y2), 0, u64::from(flags));
        }
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        self.compute_min_and_max_altitude_for_terrain_redisplay(&l88, &mut lo, &mut hi);
        let d3 = u64::from(
            (f2l(lo).trunc::<i32>())
                .wrapping_shl(16)
                .wrapping_add((f2l(hi).trunc::<u32>()).cast_signed())
                .cast_unsigned(),
        );
        self.post_message_a(
            (-2_029_270_760i32).cast_unsigned(),
            pack(l88.x1, l88.x2),
            pack(l88.y1, l88.y2),
            d3,
            u64::from(flags),
        );
        true
    }
}

// The brush descriptions (`sBrushDescriptionMap`) and the miscellaneous terrain textures read from the terrain INI file.
pub use self::r_o0_19c::{BRUSH_EXEMPLAR_GROUP, BRUSH_EXEMPLAR_TYPE};

mod r_o0_19c {
    use super::r_o0_19d::{exemplar_holder, prop_f32, prop_u8, prop_u32, prop_vec_f32, res_man};
    use super::*;
    use framework::ini::IniFile;
    use std::ffi::c_void;

    /// cSCResFilterFixedGroupAndTypeId(0x6534284a, 0x6a01fc2a) of `ReadBrushDescriptions`.
    pub const BRUSH_EXEMPLAR_TYPE: u32 = 0x6534_284a;
    pub const BRUSH_EXEMPLAR_GROUP: u32 = 0x6a01_fc2a;

    /// `ReadBrushWholeProperties`' default angle step (0.008726646f) and its degrees to radians.
    const DEFAULT_ANGLE_STEP: f32 = 0.008_726_646;
    const DEG_TO_RAD: f32 = 0.017_453_292;
    /// The upper bound of the random start angle (the double 6.2831854820251465).
    const TWO_PI_D: f64 = 6.283_185_482_025_146_5;
    /// The effect `ReadBrushUIProperties` uses when a property is missing (-365860378).
    const DEFAULT_UI_EFFECT: u32 = 0xea31_69e6;

    /// Reads boolean property `id` from the holder into `out`; returns whether it succeeded.
    fn prop_bool(h: &dyn PropertyHolderInterface, id: u32) -> Option<bool> {
        match h.get_property(id) {
            Some(p) => {
                let mut out = false;
                if p.get_property_value().get_val_bool(&mut out) & 0xff != 0 { Some(out) } else { None }
            }
            None => None,
        }
    }

    impl Terrain {
        /// Reads up to four brush components. Each component's properties are at 0x8a020200 + (i << 8) + n.
        /// Without a type (n = 5) a component is skipped; with one, it counts. A type above 11, or a missing radius vector (2), texture (0, not for types 6 and 10), neutral value (4, same), rotation (6 and 7, type 3), count (8, types 3 and 4) or effect (9, type 4) fails the whole read.
        /// The radii raise the description's radius field. Without the levels vector (3) the component is skipped.
        /// The angle is property 7 / 360 for type 3, otherwise 2*pi. Returns whether any component had a type.
        /// A radius vector shorter than five only raises the radii it actually has. The component's extra vector is left empty.
        pub fn read_brush_component_properties(h: &dyn PropertyHolderInterface, d: &mut TBrushDescription) -> bool {
            let mut count = 0i32;
            for i in 0..=3u32 {
                let base = (i << 8).wrapping_add(0x8a02_0200);
                let mut ty = 0u32;
                if !prop_u32(h, base + 5, &mut ty) {
                    continue;
                }
                count += 1;
                if ty > 11 {
                    return false;
                }
                let mut f18 = Vec::new();
                if !prop_vec_f32(h, base + 2, &mut f18) {
                    return false;
                }
                for k in 0..5 {
                    if let Some(&v) = f18.get(k)
                        && v > d.radii[k]
                    {
                        d.radii[k] = v;
                    }
                }
                let mut f30 = Vec::new();
                if !prop_vec_f32(h, base + 3, &mut f30) {
                    continue;
                }
                let b = prop_bool(h, base + 1).unwrap_or(false);
                let plain = ty != 6 && ty != 10;
                let mut f0 = 0u32;
                if plain && !prop_u32(h, base, &mut f0) {
                    return false;
                }
                let (mut f48, mut f50, mut f54) = (0u8, 0u32, 0.0f32);
                let angle;
                if plain {
                    if !prop_u8(h, base + 4, &mut f48) {
                        return false;
                    }
                    if ty == 3 {
                        if !prop_u32(h, base + 6, &mut f50) || !prop_f32(h, base + 7, &mut f54) {
                            return false;
                        }
                        angle = f54 / 360.0;
                    } else {
                        angle = BRUSH_TWO_PI;
                    }
                } else {
                    angle = BRUSH_TWO_PI;
                }
                let mut f4c = 0u32;
                if ty.wrapping_sub(3) <= 1 && !prop_u32(h, base + 8, &mut f4c) {
                    return false;
                }
                let mut eff = [0u32; 2];
                if ty == 4 && !Terrain::get_effect_id_property(h, base + 9, &mut eff) {
                    return false;
                }
                d.components.push(Rc::new(TBrushInfo {
                    texture_instance: f0,
                    component: ty.cast_signed(),
                    texture: RefCell::new(None),
                    angle_index: u32::from(b),
                    texture_values: f18,
                    lake_bed_values: f30,
                    neutral_value: f48,
                    max_decals_per_vertex: f4c,
                    texture_instance_id: f50,
                    rotation_range: angle,
                    effect_type_id: eff[0],
                    effect_group_id: eff[1],
                }));
            }
            count > 0
        }

        /// Reads the whole-brush properties. The angle step (property 0x8a020102, in degrees) is converted to radians, and a flag records whether it is nonzero; without it the flag is set and the step is 0.008726646.
        /// The start angle is a random value in [0, 2*pi) from the shared random source, unless the step is 0 (then it is 0, with no random draw). The second angle is 0.
        /// The costs come from 0x8a020101 (zero without it). The sounds come from 0x8a020103 and 0x8a020104 (zero without them). Always returns true.
        /// A cost vector shorter than five gives zero for the remaining entries.
        pub fn read_brush_whole_properties(h: &dyn PropertyHolderInterface, d: &mut TBrushDescription) -> bool {
            let angle = if prop_f32(h, 0x8a02_0102, &mut d.angle_step) {
                let v = d.angle_step;
                d.turn_steps = u8::from(v != 0.0);
                d.angle_step = v * DEG_TO_RAD;
                if v == 0.0 {
                    0.0
                } else {
                    with_s_rand(|r| r.random_double_range_uniform(0.0, TWO_PI_D)).to_f32_lossy()
                }
            } else {
                d.turn_steps = 1;
                d.angle_step = DEFAULT_ANGLE_STEP;
                with_s_rand(|r| r.random_double_range_uniform(0.0, TWO_PI_D)).to_f32_lossy()
            };
            d.turn_angle = angle;
            d.stroke_angle = 0.0;
            let mut c = Vec::new();
            if prop_vec_f32(h, 0x8a02_0101, &mut c) {
                for k in 0..5 {
                    d.costs[k] = c.get(k).copied().unwrap_or(0.0);
                }
            } else {
                d.costs = [0.0; 5];
            }
            if !prop_u32(h, 0x8a02_0103, &mut d.scrub_sound) {
                d.scrub_sound = 0;
            }
            if !prop_u32(h, 0x8a02_0104, &mut d.end_sound) {
                d.end_sound = 0;
            }
            true
        }

        /// Reads the UI properties: four effects 0xaa2ed800 to 0xaa2ed803 (defaults 0xea3169e6 with 2, 1, 4, 3), and values 0xaa2ed804 and 0xaa2ed805 (defaults 0x71e5700 and 0x71e5705). Always returns true.
        pub fn read_brush_ui_properties(h: &dyn PropertyHolderInterface, d: &mut TBrushDescription) -> bool {
            let ui = &mut d.ui;
            for (k, n) in [2u32, 1, 4, 3].into_iter().enumerate() {
                let mut e = match k {
                    0 => [ui.effect0_id, ui.effect0_n],
                    1 => [ui.effect1_id, ui.effect1_n],
                    2 => [ui.effect2_id, ui.effect2_n],
                    _ => [ui.effect3_id, ui.effect3_n],
                };
                if !Terrain::get_effect_id_property(h, 0xaa2e_d800 + k.trunc::<u32>(), &mut e) {
                    e = [DEFAULT_UI_EFFECT, n];
                }
                let (id, num) = match k {
                    0 => (&mut ui.effect0_id, &mut ui.effect0_n),
                    1 => (&mut ui.effect1_id, &mut ui.effect1_n),
                    2 => (&mut ui.effect2_id, &mut ui.effect2_n),
                    _ => (&mut ui.effect3_id, &mut ui.effect3_n),
                };
                *id = e[0];
                *num = e[1];
            }
            if !prop_u32(h, 0xaa2e_d804, &mut ui.value0) {
                ui.value0 = 0x071e_5700;
            }
            if !prop_u32(h, 0xaa2e_d805, &mut ui.value1) {
                ui.value1 = 0x071e_5705;
            }
            true
        }

        /// Reads one brush description from its resource key. Does nothing if the instance is already in the brush map or the exemplar fails to load (resource manager `GetResource`, IID 0xa52160f5).
        /// Otherwise builds a zeroed description with five zero radii and the instance set, then reads the whole-brush and component properties, and the UI properties if the component read succeeded. Once inserted, the entry is kept even if a read fails.
        pub fn read_brush_description(key: &PersistResourceKey, _ctx: *mut c_void) {
            if with_statics(|s| s.brush_description_map.contains_key(&key.instance_id)) {
                return;
            }
            let Some(rm) = res_man() else { return };
            let Some(h) = exemplar_holder(&*rm, key) else { return };
            let mut d = TBrushDescription { scrub_arg: key.instance_id, radii: vec![0.0; 5], ..Default::default() };
            Self::read_brush_whole_properties(&*h, &mut d);
            if Self::read_brush_component_properties(&*h, &mut d) {
                Self::read_brush_ui_properties(&*h, &mut d);
                with_statics(|s| s.brush_description_map.insert(key.instance_id, d));
            }
        }

        /// Releases each component's texture, in map order, and empties the brush map.
        pub fn release_brush_descriptions() {
            let map = with_statics(|s| std::mem::take(&mut s.brush_description_map));
            for d in map.values() {
                for c in &d.components {
                    c.texture.borrow_mut().take();
                }
            }
        }

        /// Does nothing without a resource manager. Otherwise releases the existing descriptions and reads one for each key in the resource key list, filtered to group 0x6534284a and type 0x6a01fc2a, in enumeration order.
        pub fn read_brush_descriptions() {
            let Some(rm) = res_man() else { return };
            Self::release_brush_descriptions();
            let filter =
                ::av_res::res_filter::ResFilterFixedGroupAndTypeId::new(BRUSH_EXEMPLAR_TYPE, BRUSH_EXEMPLAR_GROUP);
            let f = |k: &PersistResourceKey| filter.is_key_included(k);
            if let Some(keys) = rm.get_available_resource_list(Some(&f)) {
                for key in &keys {
                    Self::read_brush_description(key, std::ptr::null_mut());
                }
            }
        }

        /// Reads the misc textures from the terrain INI file, in the section named `<kTerrainTypeNames[0]>MiscTextures`.
        /// The `HighCliff`, `LowCliff` and `Beach` entries (converted to a pointer-sized integer, truncated) go to the high-cliff, low-cliff and beach texture ID lists, and to the terrain-type texture list for type 0.
        /// Then the fixed texture IDs 19, 20, 224, 17, 16 and 21 are added.
        pub fn read_misc_textures_for_terrain_types(ini: &IniFile) {
            let section = format!("{}MiscTextures", K_TERRAIN_TYPE_NAMES[0]);
            for (k, key) in ["HighCliff", "LowCliff", "Beach"].into_iter().enumerate() {
                if let Some(v) = ini.read_entry(&section, key) {
                    let id = super::convert_to_uint_ptr(v.as_bytes()).trunc::<u32>();
                    set_misc_tex_res_id(k, id);
                    Terrain::add_to_terrain_type_texture_list(0, id);
                }
            }
            for t in [19u32, 20, 224, 17, 16, 21] {
                Terrain::add_to_terrain_type_texture_list(0, t);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// J1-F-app: the COM object of Terrain (COM_CreateTerrain, the interface lookup).
// ---------------------------------------------------------------------------------------------

mod j1_com {
    use super::*;

    /// Returns the terrain's class ID, `0xe98f_9525`.
    pub const CLSID_TERRAIN: u32 = 0xe98f_9525;

    impl Terrain {
        /// Allocates the terrain (0x280 bytes) and runs [`Terrain::new`], then wraps it in an `Rc` whose `me` is the terrain itself, as its message-target interface.
        pub fn new_rc() -> Rc<Self> {
            let t = Rc::new_cyclic(|w| {
                let t = Terrain::new();
                *t.me.borrow_mut() = w.clone();
                t
            });
            crate::thread_state::THREAD_STATE.with(|tls| tls.terrains.publish(&t));
            t
        }

        /// The terrain behind a terrain interface handle, read from this crate's typed slot: water,
        /// lava and ripples use terrain methods the interface does not carry. None for a terrain
        /// this crate did not create (a test double).
        pub fn concrete(t: &Rc<dyn av_iface::TerrainInterface>) -> Option<Rc<Terrain>> {
            crate::thread_state::THREAD_STATE.with(|tls| tls.terrains.get(t))
        }
    }

    /// The concrete face of the terrain. Companion code (water ripple, volcano lava, surface water) calls its non-virtual methods, reached through an interface lookup keyed by the class ID 0xe98f9525.
    /// The interface lookup does not answer that ID.
    impl framework::object::InterfaceId for Terrain {
        const IID: u32 = CLSID_TERRAIN;
    }
    framework::role_slot!(Terrain);

    impl Object for Terrain {
        // interface answers the faces listed here, plus the concrete one above.
        // Reference counting uses the defaults: the last release only runs the destructor, and the `Rc` frees the memory, so no count is kept.
        framework::interfaces! { Terrain {
            dyn Serializable => |o| o.rc().map(|r| r as Rc<dyn Serializable>),
            dyn Object => |o| o.rc().map(|r| r as Rc<dyn Object>),
            dyn framework::message2::MessageTarget2Interface => |o| o.rc().map(|r| r as Rc<dyn framework::message2::MessageTarget2Interface>),
            dyn av_iface::TerrainMapInterface => |o| o.rc().map(|r| r as Rc<dyn av_iface::TerrainMapInterface>),
            dyn av_iface::TerrainInterface => |o| o.rc().map(|r| r as Rc<dyn av_iface::TerrainInterface>),
            struct Terrain => |o| o.rc(),
        } }
    }

    impl Terrain {
        /// `this` as the `Rc` [`Terrain::new_rc`] made (None for a bare `Terrain::new`).
        pub fn rc(&self) -> Option<Rc<Terrain>> {
            self.me.borrow().upgrade()
        }
    }

    /// The `TerrainMapInterface` face: its slots call the inherent methods.
    impl av_iface::TerrainMapInterface for Terrain {
        fn init(&self) -> bool {
            Terrain::init(self)
        }
        fn shutdown(&self) -> bool {
            Terrain::shutdown(self)
        }
        fn is_initialized(&self) -> bool {
            Terrain::is_initialized(self)
        }
        fn cell_width(&self) -> f32 {
            Terrain::cell_width(self)
        }
        fn cell_count_x(&self) -> i32 {
            Terrain::cell_count_x(self).cast_signed()
        }
        fn cell_count_z(&self) -> i32 {
            Terrain::cell_count_z(self).cast_signed()
        }
        fn get_vert_index(&self, x: i32, z: i32) -> i32 {
            Terrain::get_vert_index(self, x, z)
        }
        fn get_vertex(&self, index: i32, x_out: &mut i32, z_out: &mut i32) {
            Terrain::get_vertex(self, index, x_out, z_out);
        }
        fn location_is_in_bounds(&self, x: f32, z: f32) -> bool {
            Terrain::location_is_in_bounds(self, x, z)
        }
        fn get_altitude(&self, x: f32, z: f32) -> f32 {
            Terrain::get_altitude(self, x, z)
        }
        fn get_altitude_by_index(&self, index: i32) -> f32 {
            Terrain::get_altitude_by_index(self, index)
        }
        fn get_altitude_at_vertex(&self, x: i32, z: i32) -> f32 {
            Terrain::get_altitude_at_vertex(self, x, z)
        }
        fn get_altitudes(&self, rect: &GridRect<i32>, out_values: &mut [f32], row_stride: i64, col_stride: i64) {
            Terrain::get_altitudes(self, rect, out_values, row_stride, col_stride);
        }
        fn get_water_depths(&self, rect: &GridRect<i32>, out_values: &mut [f32], row_stride: i64, col_stride: i64) {
            Terrain::get_water_depths(self, rect, out_values, row_stride, col_stride);
        }
        fn get_cell_corner_altitudes(&self, x: u32, z: u32, out_values: &mut [f32; 4]) {
            Terrain::get_cell_corner_altitudes(self, x, z, out_values);
        }
        fn get_max_surface_level(&self, x: u32, z: u32) -> f32 {
            Terrain::get_max_surface_level(self, x, z)
        }
        fn get_altitude_at_nearest_grid(&self, x: f32, z: f32) -> f32 {
            Terrain::get_altitude_at_nearest_grid(self, x, z)
        }
        fn get_altitude_check_sum(&self, rect: &GridRect<i32>) -> f32 {
            Terrain::get_altitude_check_sum(self, rect)
        }
        fn min_height(&self) -> f32 {
            Terrain::min_height(self)
        }
        fn max_height(&self) -> f32 {
            Terrain::max_height(self)
        }
        fn min_allowed_height(&self) -> f32 {
            Terrain::min_allowed_height(self)
        }
        fn max_allowed_height(&self) -> f32 {
            Terrain::max_allowed_height(self)
        }
        fn get_terrain_grid_index(&self, x: f32, z: f32) -> i32 {
            Terrain::get_terrain_grid_index(self, x, z)
        }
        fn get_face_normal(&self, x: f32, z: f32, out_normal: &mut Vector3) {
            Terrain::get_face_normal(self, x, z, out_normal);
        }
        fn get_lerped_normal(&self, x: f32, z: f32, out_normal: &mut Vector3) {
            Terrain::get_lerped_normal(self, x, z, out_normal);
        }
        fn get_vertex_normal(&self, x: u32, z: u32, out_normal: &mut Vector3) {
            Terrain::get_vertex_normal(self, x, z, out_normal);
        }
        fn get_sea_level(&self) -> f32 {
            Terrain::get_sea_level(self)
        }
        fn get_water_level_by_index(&self, index: i32) -> f32 {
            Terrain::get_water_level_by_index(self, index)
        }
        fn get_water_level_xz(&self, x: f32, z: f32) -> f32 {
            Terrain::get_water_level(self, x, z)
        }
        fn get_lerped_water_level(&self, x: f32, z: f32) -> f32 {
            Terrain::get_lerped_water_level(self, x, z)
        }
        fn get_water_depth_at_vertex(&self, x: i32, z: i32) -> f32 {
            Terrain::get_water_depth_at_vertex(self, x, z)
        }
        fn cell_has_water(&self, x: u32, z: u32) -> bool {
            Terrain::cell_has_water(self, x, z)
        }
        fn cell_has_land(&self, x: u32, z: u32) -> bool {
            Terrain::cell_has_land(self, x, z)
        }
        fn is_land_vertex(&self, x: u32, z: u32) -> bool {
            Terrain::is_land_vertex_at(self, x, z)
        }
        fn is_water_vertex(&self, x: u32, z: u32) -> bool {
            Terrain::is_water_vertex_at(self, x, z)
        }
        fn is_sea_vertex(&self, x: u32, z: u32) -> bool {
            Terrain::is_sea_vertex_at(self, x, z)
        }
        fn are_sea_vertices(&self, rect: &GridRect<i32>) -> bool {
            Terrain::are_sea_vertices(self, rect)
        }
    }
    /// The `TerrainInterface` face: its slots call the inherent methods.
    impl av_iface::TerrainInterface for Terrain {
        /// Runs post-city-init through this face: [`Terrain::do_post_city_init`], with the terrain itself as the render seam and the SL services ([`SlTerrainPostCityInitHost`]).
        /// The view slot is a single pointer: a view read from the save (`terrain_view_com`) is the `terrain_view` used here.
        fn do_post_city_init(&self) {
            let me = self.me.borrow().upgrade().expect("cSTETerrain: not in an Rc (new_rc)");
            if self.terrain_view.borrow().is_none() {
                let com = self.terrain_view_com.borrow().clone();
                if let Some(v) = com {
                    *self.terrain_view.borrow_mut() = Some(v.view.clone());
                }
            }
            let host = SlTerrainPostCityInitHost {
                com: RefCell::new(self.terrain_view_com.borrow().clone()),
                water: self.surface_water.borrow().clone(),
                queued: RefCell::new(Vec::new()),
            };
            Terrain::do_post_city_init(self, me as Rc<dyn crate::terrain_view3_d::TerrainRenderTerrain>, &host);
            *self.terrain_view_com.borrow_mut() = host.com.borrow().clone();
            if let Some(view) = self.terrain_view.borrow().clone() {
                host.flush_renderer(&view.borrow());
            }
        }
        fn set_terrain_type(&self, terrain_type: i32) -> bool {
            Terrain::set_terrain_type(self, terrain_type)
        }
        fn terrain_type(&self) -> i32 {
            Terrain::terrain_type(self)
        }
        fn create_flat_areas(&self, enabled: bool) {
            Terrain::create_flat_areas(self, enabled);
        }
        fn create_shore_cliffs(&self, enabled: bool) -> bool {
            Terrain::create_shore_cliffs(self, enabled)
        }
        fn set_sea_level(&self, sea_level: f32) -> bool {
            Terrain::set_sea_level(self, sea_level)
        }
        fn change_sea_level(&self, is_raise: bool) -> bool {
            Terrain::change_sea_level(self, is_raise)
        }
        fn get_default_terrain_raise_lower_amount(&self) -> f32 {
            Terrain::get_default_terrain_raise_lower_amount(self)
        }
        fn change_terrain_level(&self, is_raise: bool, amount: f32) {
            Terrain::change_terrain_level(self, is_raise, amount);
        }
        // This slot calls the inherent `set_altitude`. Calling the trait method by this name would recurse forever (rustc's unconditional_recursion lint), breaking `UpdateTerrainHeights` in PlaceNetwork.
        fn set_altitude_by_index(&self, index: i32, altitude: f32) {
            Terrain::set_altitude(self, index, altitude);
        }
        fn set_altitude_at_vertex(&self, x: i32, z: i32, altitude: f32) {
            Terrain::set_altitude_at_vertex(self, x, z, altitude);
        }
        fn set_altitude_rect(
            &self,
            out_rect: &mut GridRect<i32>,
            altitude: f32,
            redisplay: bool,
            redisplay_flags: u32,
        ) {
            Terrain::set_altitude_rect(self, out_rect, altitude, redisplay, redisplay_flags);
        }
        fn lock_altitude(&self, out_rect: &mut GridRect<i32>, lock: bool) {
            Terrain::lock_altitude(self, out_rect, lock);
        }
        fn number_of_water_vertices(&self) -> i32 {
            Terrain::number_of_water_vertices(self)
        }
        fn number_of_water_vertices_rect(&self, rect: &GridRect<i32>) -> i32 {
            Terrain::number_of_water_vertices_in_rect(self, rect)
        }
        fn get_sediment_value(&self, slope: f32, moisture: f32) -> f32 {
            Terrain::get_sediment_value(self, slope, moisture)
        }
        fn start_flood(&self) {
            Terrain::start_flood(self);
        }
        fn apply_brush(&self, brush: u32, out_brush_parameters: &mut TerrainBrushParameters) -> bool {
            Terrain::apply_brush(self, brush, out_brush_parameters)
        }
        fn get_brush_exemplar_id(&self, brush_type: TerrainBrushTypes, out_brush_exemplar_id: &mut u32) -> bool {
            Terrain::get_brush_exemplar_id(self, brush_type, out_brush_exemplar_id)
        }
        fn begin_brush_scrub(&self, brush: u32, flags: u32) {
            Terrain::begin_brush_scrub(self, brush, flags);
        }
        fn end_brush_scrub(&self, brush: u32, flags: u32) {
            Terrain::end_brush_scrub(self, brush, flags);
        }
        fn brush_radius(&self, brush: u32) -> f32 {
            Terrain::brush_radius(self, brush)
        }
        fn get_cost_per_brush_application(&self, brush: u32) -> i64 {
            Terrain::get_cost_per_brush_application(self, brush)
        }
        fn get_ui_elements_for_brush(
            &self,
            brush: u32,
            out_ui_elements_for_brush: &mut TerrainUIElementsForBrush,
        ) -> bool {
            Terrain::get_ui_elements_for_brush(self, brush, out_ui_elements_for_brush)
        }
        fn update_wave_producers(&self) {
            Terrain::update_wave_producers(self);
        }
        fn is_good_wave_producer_location(&self, x: f32, y: f32, z: f32) -> bool {
            Terrain::is_good_wave_producer_location(self, x, y, z)
        }
        /// Returns the stored terrain view as its `TerrainViewInterface` interface; a null view stays null.
        /// The view's COM face answers ID 0x6771477d; a view set without one gets its face here.
        fn get_view(&self) -> Option<Rc<dyn TerrainViewInterface>> {
            if let Some(com) = self.terrain_view_com.borrow().clone() {
                return Some(com as Rc<dyn TerrainViewInterface>);
            }
            let view = self.terrain_view.borrow().clone()?;
            Some(crate::terrain_view3_d::TerrainView3DCom::wrap(view) as Rc<dyn TerrainViewInterface>)
        }
        fn do_lighting(&self, rect: &GridRect<i32>) {
            Terrain::do_lighting(self, rect);
        }
        fn redisplay_terrain_points(
            &self,
            redisplay_lighting: bool,
            redisplay_neighbors: bool,
            lo: &GridPoint<i32>,
            hi: &GridPoint<i32>,
            flags: u32,
        ) {
            Terrain::redisplay_terrain_points(self, redisplay_lighting, redisplay_neighbors, lo, hi, flags);
        }
        fn redisplay_terrain_rect(
            &self,
            redisplay_lighting: bool,
            redisplay_neighbors: bool,
            rect: &GridRect<i32>,
            flags: u32,
        ) {
            Terrain::redisplay_terrain_rect(self, redisplay_lighting, redisplay_neighbors, rect, flags);
        }
        fn is_triangulation_flipped(&self, x: u32, z: u32) -> bool {
            Terrain::is_triangulation_flipped(self, x, z)
        }
        fn hide_terrain_cell(&self, x: u32, z: u32, hidden: bool) {
            Terrain::hide_terrain_cell(self, x, z, hidden);
        }
        fn hide_even_triangle(&self, x: u32, z: u32, hidden: bool) {
            Terrain::hide_even_triangle(self, x, z, hidden);
        }
        fn hide_odd_triangle(&self, x: u32, z: u32, hidden: bool) {
            Terrain::hide_odd_triangle(self, x, z, hidden);
        }
        fn is_even_triangle_hidden(&self, x: u32, z: u32) -> bool {
            Terrain::is_even_triangle_hidden(self, x, z)
        }
        fn is_odd_triangle_hidden(&self, x: u32, z: u32) -> bool {
            Terrain::is_odd_triangle_hidden(self, x, z)
        }
        fn is_whole_cell_hidden(&self, x: u32, z: u32) -> bool {
            Terrain::is_whole_cell_hidden(self, x, z)
        }
        fn is_point_hidden(&self, x: f32, z: f32) -> bool {
            Terrain::is_point_hidden(self, x, z)
        }
        fn start_accumulating_texture_updates(&self) {
            Terrain::start_accumulating_texture_updates(self);
        }
        fn stop_accumulating_texture_updates(&self) {
            Terrain::stop_accumulating_texture_updates(self);
        }
        fn is_accumulating_texture_updates(&self) -> bool {
            Terrain::is_accumulating_texture_updates(self)
        }
        fn set_terrain_cell_flags(&self, x: u32, z: u32, flags: u32) -> bool {
            Terrain::set_terrain_cell_flags(self, x, z, flags)
        }
        fn get_terrain_cell_flags(&self, x: u32, z: u32) -> u32 {
            Terrain::get_terrain_cell_flags(self, x, z)
        }
        fn get_water_surface_display_state(&self) -> bool {
            Terrain::get_water_surface_display_state(self)
        }
        fn set_water_surface_display_state(&self, display_state: bool) {
            Terrain::set_water_surface_display_state(self, display_state);
        }
        fn get_plumbing_info_display_state(&self) -> bool {
            Terrain::get_plumbing_info_display_state(self)
        }
        fn set_plumbing_info_display_state(&self, display_state: bool) {
            Terrain::set_plumbing_info_display_state(self, display_state);
        }
        fn begin_long_terrain_operation(&self) {
            Terrain::begin_long_terrain_operation(self);
        }
        fn end_long_terrain_operation(&self) {
            Terrain::end_long_terrain_operation(self);
        }
        fn reconcile_edges_with_neighboring_cities(&self, skip_neighbors: bool, force_update: bool, keep_edges: bool) {
            Terrain::reconcile_edges_with_neighboring_cities(self, skip_neighbors, force_update, keep_edges);
        }
        fn save_obliterated(&self, persist_db_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
            Terrain::save_obliterated(self, persist_db_segment)
        }
    }

    impl Serializable for Terrain {
        /// Serializes the terrain via [`Terrain::write`].
        fn write(&self, s: &dyn OStream) -> bool {
            Terrain::write(self, s)
        }
        /// Reads the terrain from the input stream via [`Terrain::read`].
        fn read(&self, s: &dyn IStream) -> bool {
            Terrain::read(self, s)
        }
        framework::gzclsid! {
            /// Returns the terrain's class ID, `CLSID_STE_TERRAIN`.
            return CLSID_TERRAIN
        }
    }
}

/// Reads the saved 3D terrain view (class ID 0xc9b84e10) from the stream as the view's wrapper object.
fn read_terrain_view_com(s: &dyn IStream) -> Option<Rc<crate::terrain_view3_d::TerrainView3DCom>> {
    ::av_lib::load_save::read_serializable(s, false).ok().flatten()
}

mod apron;
pub use apron::{
    SEAM_MATCH_EPS_M, TerrainApron, cell_face_normals, connected_beyond_row, register_seam_to_owner, seam_connects,
};
mod render_only;
pub use render_only::{MoistureLookup, RenderTerrainRecords};
#[cfg(test)]
mod tests_apron;
#[cfg(test)]
mod tests_giant_texture_grid;
#[cfg(test)]
pub(crate) mod tests_render_only;

#[cfg(test)]
mod tests_read_view {
    use super::*;

    /// Read gets the terrain view back by its class ID 0xc9b84e10. The view answers its own query with itself, so the saved view and its settings, such as the grid, are kept.
    #[test]
    fn a_saved_terrain_view_comes_back() {
        let view = crate::terrain_view3_d::TerrainView3DCom::new();
        let is = av_testkit::ObjectIStream::new(vec![view.clone() as Rc<dyn Serializable>]);
        let read = read_terrain_view_com(&*is as &dyn IStream);
        assert!(read.is_some_and(|v| std::ptr::addr_eq(Rc::as_ptr(&v), Rc::as_ptr(&view))));
    }
}

#[cfg(test)]
mod tests_d6 {
    use super::*;

    /// `MinAllowedHeight` and `MaxAllowedHeight` return the statics `kMinTerrainHeight` and `kMaxTerrainHeight`, which `ReadTuningParameters` overwrites from the tuning exemplar (properties 0x48cd7b27 and 0x48cd7b26), rather than their initial 5.0 and 200.0.
    /// `SmoothenNetwork` takes `MaxAllowedHeight` + 20 as the top of its height range.
    #[test]
    fn allowed_heights_follow_the_tuned_statics() {
        let t = Terrain::new();
        set_tunables(TerrainTunables::default());
        assert_eq!((t.min_allowed_height(), t.max_allowed_height()), (5.0, 200.0));
        let tu = TerrainTunables { min_terrain_height: 50.0, max_terrain_height: 5000.0, ..TerrainTunables::default() };
        set_tunables(tu);
        assert_eq!((t.min_allowed_height(), t.max_allowed_height()), (50.0, 5000.0));
        set_tunables(TerrainTunables::default());
    }
}

#[cfg(test)]
mod tests_moisture_rect {
    use super::*;

    /// Records each rect the terrain hands to the weather's `UpdateMoisture`.
    #[derive(Default)]
    struct Moisture {
        rects: RefCell<Vec<GridRect<i32>>>,
    }
    impl Object for Moisture {}
    impl FakeWeatherSimulatorInterface for Moisture {
        fn update_moisture(&self, rect: &GridRect<i32>) {
            self.rects.borrow_mut().push(*rect);
        }
    }

    /// Behaviour: the terrain's moisture update hands the weather simulator its cell rect in world units, each
    /// coordinate times 16 (a cell's width), so the weather's `UpdateMoisture`, which divides by 16 again, covers the
    /// same cells.
    /// Why: the original's `Terrain::UpdateMoistureValues` converts the rect's four ints to floats, multiplies
    /// them by a constant vector of 16.0 and truncates them back before the call. Given the cell rect itself, a city
    /// load's moisture rebuild (from `AssignSurfaceTexturesAndColors`, once the vertex normals exist) covered only
    /// the top-left 8 x 8 moisture cells of the big city, and the saved moisture map kept the earlier pass's values,
    /// made before the normals, everywhere else (the original's own load and save of E2E-Big-City-10y.sc4 differs
    /// there).
    #[test]
    fn the_moisture_update_gets_the_rect_in_world_units() {
        let t = Terrain::new();
        let weather = Rc::new(Moisture::default());
        *t.weather_sim.borrow_mut() = Some(weather.clone());
        t.update_moisture_values(&GridRect { x1: 0, y1: 2, x2: 127, y2: 64 });
        assert_eq!(*weather.rects.borrow(), vec![GridRect { x1: 0, y1: 32, x2: 2032, y2: 1024 }]);
    }
}

#[cfg(test)]
mod tests_overlay_managers_in_renderer;
#[cfg(test)]
mod tests_set_altitude_bounds;

#[cfg(test)]
mod tests_grid;

#[cfg(test)]
mod tests_brushes_water;

#[cfg(test)]
mod tests_dig;

#[cfg(test)]
mod tests_corrupt_counts {
    use super::*;
    use av_testkit::RamSegment;

    fn misc_record(version: u16, x: u32, z: u32, ty: i32) -> Vec<u8> {
        let mut b = version.to_le_bytes().to_vec();
        b.extend(x.to_le_bytes());
        b.extend(z.to_le_bytes());
        b.extend(ty.to_le_bytes());
        for _ in 0..3 {
            b.extend(1.0f32.to_le_bytes());
        }
        b
    }

    fn load_misc(t: &Terrain, bytes: Vec<u8>) -> bool {
        let seg = RamSegment::new();
        seg.set_record(TERRAIN_MISC_TYPE, TERRAIN_RECORD_GROUP, 3, bytes);
        t.load_misc_terrain_data(Some(&seg.segment()))
    }

    /// Behaviour: a vertex count whose product would wrap, or that is zero or beyond a 4096-cell side, fails the load and keeps the previous counts. Why: the counts come from the file and size the vertex table.
    #[test]
    fn out_of_range_vertex_counts_are_rejected() {
        for (x, z) in [(0xFFFF_FFFF, 2), (65_537, 65_537), (0, 5), (5, 0), (4098, 2)] {
            let t = Terrain::new();
            let before = (t.vert_count_x.get(), t.vert_count_z.get());
            assert!(!load_misc(&t, misc_record(3, x, z, 0)), "{x}x{z}");
            assert_eq!((t.vert_count_x.get(), t.vert_count_z.get()), before);
        }
    }

    /// Behaviour: a valid grid size loads and sets the vertex count to the product. Why: the largest legal city is 4097 vertices a side.
    #[test]
    fn valid_vertex_counts_load() {
        let t = Terrain::new();
        assert!(load_misc(&t, misc_record(3, 4097, 4097, 0)));
        assert_eq!(t.vertex_count.get(), 4097 * 4097);
    }

    /// Behaviour: a version 2 or later save with terrain type 1 or more loads with terrain type 0. Why: only one terrain type exists and the tables behind it have one entry.
    #[test]
    fn unknown_terrain_type_is_reset() {
        for ty in [1, 2, -1, i32::MAX] {
            let t = Terrain::new();
            assert!(load_misc(&t, misc_record(2, 257, 257, ty)));
            assert_eq!(t.terrain_type.get(), 0);
        }
    }

    /// Behaviour: an edge altitude count of 0xFFFFFFFF fails the load without allocating. Why: the count is read from the file.
    #[test]
    fn huge_edge_altitude_count_is_rejected() {
        let seg = RamSegment::new();
        let mut b = 1u16.to_le_bytes().to_vec();
        b.extend(u32::MAX.to_le_bytes());
        seg.set_record(TERRAIN_ALTITUDES_TYPE, TERRAIN_RECORD_GROUP, 100, b);
        let mut out = Vec::new();
        assert!(!Terrain::load_edge_altitudes(0, Some(&seg.segment()), &mut out));
        assert!(out.is_empty());
    }
}

#[cfg(test)]
mod tests_idiomatic_w80 {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    /// Behaviour: the plain-data records of the terrain (vertex, tunables) are `Send + Sync`. Why: they are the part of the terrain state that can move to worker threads.
    #[test]
    fn plain_data_records_are_send_sync() {
        assert_send_sync::<TVertex>();
        assert_send_sync::<TerrainTunables>();
    }

    /// Behaviour: the safe `strtoul` replacement parses decimal, hex, prefixed hex, signs and whitespace like libc. Why: the base is chosen by the original's rule and the digits must then parse identically.
    #[test]
    fn strtoul_safe_matches_libc_semantics() {
        assert_eq!(strtoul_safe(b"123abc", 10), 123);
        assert_eq!(strtoul_safe(b"0x1F", 16), 0x1f);
        assert_eq!(strtoul_safe(b"0X1f", 16), 0x1f);
        assert_eq!(strtoul_safe(b"ff", 16), 0xff);
        assert_eq!(strtoul_safe(b"0xg", 16), 0, "a prefix without digits parses the leading 0");
        assert_eq!(strtoul_safe(b"  +42", 10), 42);
        assert_eq!(strtoul_safe(b"-1", 10), u64::from(std::ffi::c_ulong::MAX));
        assert_eq!(strtoul_safe(b"", 10), 0);
        assert_eq!(strtoul_safe(b"zzz", 10), 0);
        assert_eq!(strtoul_safe(b"99999999999999999999999", 10), u64::from(std::ffi::c_ulong::MAX));
    }

    /// Behaviour: `rz_convert_to_uint_ptr` picks base 16 for a hex letter before the first non-digit and stops at an embedded NUL. Why: resource ids in tuning text are written either way.
    #[test]
    fn convert_to_uint_picks_base() {
        assert_eq!(convert_to_uint_ptr(b"10"), 10);
        assert_eq!(convert_to_uint_ptr(b"a0"), 0xa0);
        assert_eq!(convert_to_uint_ptr(b"0x10"), 16);
        assert_eq!(convert_to_uint_ptr(b"7\0ff"), 7);
    }
}

#[cfg(test)]
mod tests_cover_bands {
    use super::tests_render_only::{records, texture_tuning};
    use super::*;
    use crate::surface_water::TWaterInfo;

    /// The test tuning with spreads of 1 to 5 cells per cover id, and one id of 9 cells (wider than a band of a
    /// small rectangle split in many bands), each with a curve that weighs every cell of its spread.
    fn varied_tuning() {
        texture_tuning();
        with_statics(|s| {
            for (&id, info) in s.surface_cover_textures.iter_mut() {
                let spread = if id == 5 { 9 } else { 1 + id % 5 };
                let last_x = spread.to_f32_lossy() * 16.0;
                let point = |x: f32, y: f32| av_iface::ResponseCurve_ResponseCurveData { x, y, ..Default::default() };
                let curve = ResponseCurve { data: vec![point(0.0, 1.0), point(last_x, 0.0)], count: 2 };
                info.curves = std::array::from_fn(|_| curve.clone());
                info.spread = [spread; 5];
                info.last_x = [last_x; 5];
            }
        });
    }

    /// A `cells` x `cells` terrain textured by its post-city init: rolling hills from deep water (past the deep sea
    /// bed limit) through shallow water and beaches up to high ground, with cliff vertices, so every branch of the
    /// cover decision is taken.
    fn hilly_terrain(cells: u32) -> Rc<Terrain> {
        let mut r = records(cells, cells, 300.0);
        let sea = r.sea_level;
        let v = cells + 1;
        for z in 0..v {
            for x in 0..v {
                let (xf, zf) = (x.to_f32_lossy(), z.to_f32_lossy());
                // Terraces 40 m high every 37 columns: their steps are cliffs.
                let terrace = if (x / 37) % 3 == 1 { 40.0 } else { 0.0 };
                let alt =
                    sea + 45.0 * (xf * 0.05).sin() * (zf * 0.037).cos() + 8.0 * (xf * 0.3 + zf * 0.2).sin() + terrace;
                let i = (z * v + x) as usize;
                r.altitudes[i] = alt;
                r.water.as_mut().expect("the test records carry water")[i] =
                    TWaterInfo { depth: (sea - alt).max(0.0), ..TWaterInfo::default() };
            }
        }
        r.min_height = r.altitudes.iter().copied().fold(f32::MAX, f32::min);
        r.max_height = r.altitudes.iter().copied().fold(f32::MIN, f32::max);
        let t = Terrain::new_render_only(r);
        // Cliff vertices scattered over the map (the build's normal pass only flags slopes past the tuning's limit).
        for (i, vertex) in t.vertices.borrow_mut().iter_mut().enumerate() {
            if i % 29 == 3 {
                vertex.flags |= 8;
            }
        }
        t
    }

    /// The land slots of every vertex, as bytes.
    fn land_bytes(t: &Terrain) -> Vec<u8> {
        t.vertices.borrow().iter().flat_map(|v| v.land.into_iter().flatten().flat_map(u16::to_le_bytes)).collect()
    }

    /// Re-textures `rect` of `t` from the vertices `start` with the cover pass split by `split`; the land bytes of
    /// the whole terrain after it, and whether the pass ran in bands.
    fn retexture(t: &Terrain, start: &[TVertex], rect: GridRect<i32>, split: CoverSplit) -> (Vec<u8>, bool) {
        t.vertices.borrow_mut().copy_from_slice(start);
        let mut r = rect;
        let banded = t.assign_surface_textures_and_colors_split(&mut r, split);
        (land_bytes(t), banded)
    }

    /// The cover branches the terrain's vertices take, to check the test covers all of them.
    fn kinds(t: &Terrain) -> Vec<CoverKind> {
        let params = CoverParams {
            r: t.terrain_rect.get(),
            x1: 0,
            x2: 0,
            z1: 0,
            z2: 0,
            cx: t.cell_count_x.get(),
            cz: t.cell_count_z.get(),
            w: t.vert_count_x.get(),
            fdc: 0,
            spread: 0,
            beach_alt: t.sea_level.get() + read_statics_19d().k_max_beach_altitude,
            temp_range: 1.0,
            sea_level: t.sea_level.get(),
            max_deep: read_statics_19d().k_max_water_depth_for_deep_sea_bed_texture,
            min_deep: read_statics_19d().k_min_water_depth_for_deep_sea_bed_texture,
            low_cliff: 0,
            beach_id: 0,
            mbw: tunables().max_beach_width.trunc::<u8>(),
            map_base: 0,
        };
        let w = t.vert_count_x.get() as usize;
        let water = t.water();
        let water = water.water.borrow();
        let proximity = t.water_proximity.borrow();
        t.vertices
            .borrow()
            .iter()
            .enumerate()
            .map(|(i, v)| cover_kind(&params, water[i].depth, v.flags, proximity[i / w][i % w], v.altitude))
            .collect()
    }

    /// Behaviour: re-texturing a whole 512 x 512 terrain (deep water, sea bed, beaches, cliffs and land at every
    /// temperature) writes, byte for byte, the same land slots of every vertex with the cover pass split in 1 to 16
    /// row bands across the job pool as with the vertex loop on one thread. Why: the game is single-threaded, so a
    /// zoom change re-textures the map in the loop's order, and `add_land_type` depends on that order; the bands
    /// must leave every vertex with the same slots (they feed the drawing and every later texture pass).
    #[test]
    fn whole_map_bands_match_the_loop() {
        varied_tuning();
        let t = hilly_terrain(512);
        let kinds = kinds(&t);
        for kind in [CoverKind::Deep, CoverKind::Cliff, CoverKind::Water, CoverKind::Beach, CoverKind::Land] {
            assert!(kinds.contains(&kind), "the test terrain has {kind:?} vertices");
        }
        let start = t.vertices.borrow().clone();
        let whole = t.terrain_rect.get();
        let (reference, banded) = retexture(&t, &start, whole, CoverSplit::Sequential);
        assert!(!banded);
        assert!(reference.iter().any(|&b| b != 0), "the pass textures the terrain");
        for bands in [1, 3, 8, framework::threads::count().max(2)] {
            let (got, banded) = retexture(&t, &start, whole, CoverSplit::Bands(bands));
            assert!(banded, "{bands} bands ran in bands");
            assert!(got == reference, "{bands} bands: the land slots differ from the loop's");
        }
    }

    /// Behaviour: re-texturing parts of a terrain (a block inside it, and blocks on each edge and corner) writes
    /// the same land slots with 1, 2, 7 and 16 bands as the loop, including bands thinner than the widest splat.
    /// Why: a part's splats stop at its rectangle while its cliff vertices and its padding are visited outside it;
    /// the bands must clip exactly where the loop does.
    #[test]
    fn partial_rects_bands_match_the_loop() {
        varied_tuning();
        let t = hilly_terrain(160);
        let start = t.vertices.borrow().clone();
        let (cx, cz) = (t.cell_count_x.get(), t.cell_count_z.get());
        let rects = [
            GridRect { x1: 37, y1: 21, x2: 121, y2: 99 },
            GridRect { x1: 0, y1: 0, x2: cx, y2: 30 },
            GridRect { x1: cx - 40, y1: cz - 55, x2: cx, y2: cz },
            GridRect { x1: -5, y1: 60, x2: 25, y2: cz + 3 },
            GridRect { x1: 80, y1: 80, x2: 80, y2: 80 },
        ];
        for rect in rects {
            let (reference, _) = retexture(&t, &start, rect, CoverSplit::Sequential);
            for bands in [1, 2, 7, 16] {
                let (got, banded) = retexture(&t, &start, rect, CoverSplit::Bands(bands));
                assert!(banded, "{rect:?} in {bands} bands ran in bands");
                assert!(got == reference, "{rect:?} in {bands} bands: the land slots differ from the loop's");
            }
        }
    }

    /// Behaviour: a whole-map pass of a large terrain splits on its own outside a deterministic run, and never in
    /// one; a small pass never splits. Why: splitting allocates on the game thread, whose allocations the test
    /// kernel fixes, so the split is a live-only speed-up.
    #[test]
    fn only_large_live_passes_split() {
        varied_tuning();
        let t = hilly_terrain(160);
        let start = t.vertices.borrow().clone();
        let whole = t.terrain_rect.get();
        let (reference, _) = retexture(&t, &start, whole, CoverSplit::Sequential);
        let live = retexture(&t, &start, whole, CoverSplit::Auto);
        assert_eq!(live.1, framework::threads::count() > 1, "a live whole-map pass splits when there are threads");
        assert!(live.0 == reference, "a live pass gives the loop's land slots");
        {
            let _mode = framework::clock::deterministic_on_this_thread(true);
            let deterministic = retexture(&t, &start, whole, CoverSplit::Auto);
            assert!(!deterministic.1, "a deterministic pass runs the loop");
            assert!(deterministic.0 == reference, "a deterministic pass gives the loop's land slots");
        }
        let small = retexture(&t, &start, GridRect { x1: 50, y1: 50, x2: 60, y2: 60 }, CoverSplit::Auto);
        assert!(!small.1, "a brush-sized pass runs the loop");
    }

    /// Runs the current test binary again on test `name` with the jitter switch of [`framework::threads`] on, so
    /// that the bands of a parallel run finish in reverse order; the switch is read once per process.
    fn rerun_with_jitter(name: &str) {
        let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", name, "--ignored", "--test-threads=1", "--nocapture"])
            .env("AVENUE_THREADS_JITTER", "1")
            .env("AVENUE_THREADS", "4")
            .output()
            .expect("the test binary runs");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{name} under jitter:\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains("1 passed"), "{name} ran under jitter:\n{stdout}");
    }

    /// Behaviour: the banded passes match the loop with the bands finishing in reverse order. Why: a result that
    /// depends on which band finishes first would differ from the single-threaded game.
    #[test]
    fn bands_match_the_loop_under_jitter() {
        rerun_with_jitter("terrain::tests_cover_bands::jittered_bands");
    }

    /// Run by [`bands_match_the_loop_under_jitter`] with the jitter switch on.
    #[test]
    #[ignore = "run by bands_match_the_loop_under_jitter with AVENUE_THREADS_JITTER=1"]
    fn jittered_bands() {
        partial_rects_bands_match_the_loop();
        whole_map_bands_match_the_loop();
    }
}

/// Altitude edits while texture updates are accumulated: every live edit still notifies its listeners at once, and
/// only a giant city's first-open replay coalesces them into one notification at the end. This exists only in Avenue.
#[cfg(test)]
mod tests_giant_replay_defer {
    use super::tests_render_only::{records, texture_tuning};
    use super::*;
    use av_testkit::World;

    /// `TerrainEditA`: the altitudes of a rectangle changed.
    const TERRAIN_EDIT: u32 = 0x278e_6003;
    /// The water of a rectangle changed.
    const WATER_EDIT: u32 = 0x678e_6e3a;
    /// `TerrainRedisplayed`: a rectangle of the terrain must be drawn again.
    const TERRAIN_REDISPLAYED: u32 = 0x870b_c918;

    /// View utilities of a camera that sees the north and east edges of the city.
    struct NoViewUtilities;
    impl av_iface::FakeViewUtilityStatics for NoViewUtilities {
        fn get_visible_edges(&self, edge1: &mut i32, edge2: &mut i32) {
            (*edge1, *edge2) = (0, 1);
        }
    }

    /// A textured 16 x 16 terrain with a view, as the open city's terrain is once its view is set up, and a bus that
    /// records what it posts.
    fn terrain_with_view() -> (World, Rc<Terrain>) {
        let world = World::builder().bus().build();
        ctx().set_view_utility_statics(Some(Rc::new(NoViewUtilities) as Rc<dyn av_iface::ViewUtilityStatics>));
        texture_tuning();
        crate::terrain_view3_d::with_view_statics(|s| crate::terrain_view3_d::set_terrain_size_with(s, 16, 16, || 0));
        let t = Terrain::new_render_only(records(16, 16, 300.0));
        *t.terrain_view.borrow_mut() = Some(Rc::new(RefCell::new(crate::terrain_view3_d::TerrainView3D::new())));
        t.view_initialized.set(1);
        world.clear_sent();
        (world, t)
    }

    fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
        GridRect { x1, y1, x2, y2 }
    }

    /// The packed `(a << 16) + b` the terrain messages carry their rectangles in.
    fn packed(a: i32, b: i32) -> u64 {
        u64::from((a.cast_unsigned() << 16).wrapping_add(b.cast_unsigned()))
    }

    /// The types of the messages the bus recorded, in order.
    fn ids(world: &World) -> Vec<u32> {
        world.sent().iter().map(|m| m.id).collect()
    }

    /// Behaviour: in a live run, an altitude edit made while texture updates are accumulated (a god-mode brush stroke,
    /// an earthquake, a lava flow) still posts `TerrainEditA` with its own rectangle and flags, then
    /// `TerrainRedisplayed`, at once; only the surface textures wait for the end of the accumulation.
    /// Why: the network manager re-heights the roads under the edit, the props and the minimap follow the ground, and the
    /// 3D view marks the rectangle dirty from these messages; the original posts them for every edit, accumulated or not,
    /// so the deformation shows while the brush is dragged and not only on mouse-up.
    #[test]
    fn outside_a_giant_replay_accumulated_altitude_edits_still_post_per_edit() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let (world, t) = terrain_with_view();
        t.start_accumulating_texture_updates();
        assert!(t.redisplay_terrain_rect(true, false, &rect(2, 3, 5, 6), 3));
        let sent = world.sent();
        let edit = sent.iter().find(|m| m.id == TERRAIN_EDIT).expect("TerrainEditA was not posted");
        assert_eq!((edit.data(1), edit.data(2), edit.data(4)), (packed(2, 5), packed(3, 6), 3));
        assert_eq!(ids(&world), [TERRAIN_EDIT, TERRAIN_REDISPLAYED]);
        world.clear_sent();
        t.stop_accumulating_texture_updates();
        assert_eq!(ids(&world), [TERRAIN_REDISPLAYED], "the accumulated textures are redisplayed once at the end");
    }

    /// Behaviour: inside a giant city's replay, accumulated altitude edits post nothing; stopping the accumulation posts
    /// one `TerrainEditA` over the union of the edits with every edit's flags, one water notification when any edit
    /// changed water, then `TerrainRedisplayed` over the textured union.
    /// Why: a converted city's replay levels the ground under thousands of lots, and notifying the network manager, the
    /// props and the 3D view for each one cost seconds; the listeners coalesce what they get into one dirty rectangle
    /// anyway, so one notification over the union, before the first frame, gives them the same work.
    #[test]
    fn inside_a_giant_replay_altitude_edits_are_notified_once_at_the_end() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let (world, t) = terrain_with_view();
        t.start_accumulating_texture_updates();
        with_giant_replay_defer_terrain(|| {
            assert!(giant_replay_defer_terrain());
            t.redisplay_terrain_rect(true, false, &rect(2, 3, 5, 6), 1);
            t.redisplay_terrain_rect(true, true, &rect(8, 1, 9, 4), 2);
        });
        assert!(!giant_replay_defer_terrain(), "off after the replay");
        assert!(world.sent().is_empty(), "nothing is posted while the replay builds: {:?}", ids(&world));
        t.stop_accumulating_texture_updates();
        let sent = world.sent();
        assert_eq!(ids(&world), [TERRAIN_EDIT, WATER_EDIT, TERRAIN_REDISPLAYED]);
        let (edit, water) = (&sent[0], &sent[1]);
        assert_eq!((edit.data(1), edit.data(2), edit.data(4)), (packed(2, 9), packed(1, 6), 3));
        assert_eq!((water.data(1), water.data(2), water.data(4)), (packed(2, 9), packed(1, 6), 3));
        world.clear_sent();
        t.start_accumulating_texture_updates();
        t.stop_accumulating_texture_updates();
        assert!(world.sent().is_empty(), "an empty accumulation notifies nothing");
    }

    /// Behaviour: the replay switch is never on in a deterministic run, so accumulated edits post per edit there too,
    /// and it goes back to what it was when the replay unwinds.
    /// Why: deterministic runs must post exactly the original's messages; a panicking replay must never leave the
    /// switch on for the city played next.
    #[test]
    fn the_terrain_replay_switch_is_off_in_deterministic_runs_and_after_a_panic() {
        {
            let _mode = framework::clock::deterministic_on_this_thread(true);
            let (world, t) = terrain_with_view();
            t.start_accumulating_texture_updates();
            with_giant_replay_defer_terrain(|| {
                assert!(!giant_replay_defer_terrain());
                t.redisplay_terrain_rect(true, false, &rect(2, 3, 5, 6), 3);
            });
            assert_eq!(ids(&world), [TERRAIN_EDIT, TERRAIN_REDISPLAYED]);
        }
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let unwound = std::panic::catch_unwind(|| with_giant_replay_defer_terrain(|| panic!("replay failed")));
        assert!(unwound.is_err());
        assert!(!giant_replay_defer_terrain(), "the switch stays on after a panic");
        with_giant_replay_defer_terrain(|| {
            with_giant_replay_defer_terrain(|| {});
            assert!(giant_replay_defer_terrain(), "a nested replay turned the switch off");
        });
    }
}
