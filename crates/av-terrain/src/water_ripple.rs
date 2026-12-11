//! Static state for the water-ripple effect, built by this module's initializer.
//! The color constants are Rust constants.
//! Ripple animation methods (shore detection, ripple creation, animation ticks, message
//! handling, update) live in the same impl block.
//! Unlike the original game, the ripple list is a `Vec<TRipple>` using only push, pop and
//! ordered erase. A ripple reference is the index of that ripple in the shore's list.

use av_api::msg::MessageId;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use av_api::msg;
use av_api::services::ctx;
use av_iface::types::GridRect;
use av_iface::*;
use framework::class_registry::LocalTime;
use framework::message2::Subscriptions;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;
use framework::{match_msg, subscriptions};

/// Salt `XORed` into the seed of the ripple random generator.
pub const RAND_GEN_SEED_XOR: u32 = 0x8c09_c57a;

/// Sentinel rectangle with all four coordinates set to `i32::MAX`.
pub const K_NON_INTX_RECT: GridRect<i32> = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MAX, y2: i32::MAX };
/// Empty integer rectangle: minimum corner at `i32::MAX`, maximum corner at `i32::MIN`, so a union with any rectangle yields that rectangle.
pub const K_EMPTY_INT_RECT: GridRect<i32> = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };

/// Packed render state, zeroed at startup.
pub static PACKED_RENDER_STATE: Mutex<[u32; 2]> = Mutex::new([0; 2]);
/// Random number generator for ripple placement, seeded at startup.
pub static RAND_GEN: Mutex<Option<Random>> = Mutex::new(None);
/// Width of each quad.
pub static K_QUAD_WIDTH: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// Texture U increment applied per quad.
pub static K_TEXTURE_U_INCREMENT_PER_QUAD: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// Width of the water-side ribbon.
pub static K_WATER_SIDE_RIBBON_WIDTH: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// Width of the land-side ribbon.
pub static K_LAND_SIDE_RIBBON_WIDTH: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// Vertex alpha values for land vertices.
pub static K_LAND_VERTEX_ALPHA: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// Vertex alpha values for water vertices.
pub static K_WATER_VERTEX_ALPHA: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// Random variation applied to the water-side ribbon width.
pub static K_WATER_SIDE_RIBBON_WIDTH_VARIATION: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// Angle threshold above which a shore corner counts as concave.
pub static K_CONCAVITY_THRESHOLD_ANGLE: Mutex<Vec<f32>> = Mutex::new(Vec::new());

// Scalar settings with their initial values.
// Ripples are enabled by default.
pub static K_B_RIPPLES_ENABLED: AtomicBool = AtomicBool::new(true);
/// Minimum shore size required before ripples are placed.
pub static K_MIN_SHORE_SIZE_FOR_PLACEMENT: AtomicU32 = AtomicU32::new(10);
/// Height of land vertices above sea level, stored as f32 bits (2.0).
pub static K_LAND_VERTEX_HT_ABOVE_SEA_LEVEL: AtomicU32 = AtomicU32::new(0x4000_0000);
/// Microseconds per frame: 1,000,000.
pub static K_MICRO_SECS_PER_FRAME: AtomicU32 = AtomicU32::new(1_000_000);
/// Threshold on the terrain update area: 850.
pub static K_TERRAIN_UPDATE_AREA_THRESHOLD: AtomicU32 = AtomicU32::new(850);
/// Number of steps for alpha increment, read as an integer.
pub static K_ALPHA_INCREMENT_STEPS: AtomicI32 = AtomicI32::new(5);
/// Whether the render-state object has been created; checked in Update.
pub static B_RENDER_STATE_OBJECT_INITED: AtomicBool = AtomicBool::new(false);
/// Whether the ripple module has been initialized.
pub static B_INITED: AtomicBool = AtomicBool::new(false);
/// Minimum microseconds per frame, initially 0.
pub static K_MIN_MICRO_SECS_PER_FRAME: AtomicI32 = AtomicI32::new(0);
/// Maximum microseconds per frame, initially 0.
pub static K_MAX_MICRO_SECS_PER_FRAME: AtomicI32 = AtomicI32::new(0);
/// Spline evaluation step sizes, five entries.
pub static K_SPLINE_EVALUATION_INTERVAL: Mutex<[f32; 5]> = Mutex::new([0.0; 5]);

/// Constant 1.0.
const K_ONE: f32 = 1.0;
/// Tipos de mensagem que Init registra e Shutdown remove no `SL::spMS2` (663642115, -1994976106).
pub const MSG_TERRAIN_EDIT_A: u32 = <msg::TerrainEditA as MessageId>::ID;
pub const MSG_TERRAIN_EDIT_B: u32 = <msg::TerrainEditB as MessageId>::ID;
/// Message subscriptions: terrain edit first, then water wave.
/// Subscribed in this order on init and removed in the same order on shutdown.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::TerrainEditA, msg::TerrainEditB];
/// Prioridade de tickable no `SL::ATM()` (`movl $0xc0`, Init/Shutdown).
pub const TICK_PRIORITY: u32 = 0xc0;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Access to the shared random generator, in the order of the original's calls (sequential).
/// Unlike the original game, without the initializer the first use seeds with the clock.
pub fn with_s_rand_gen<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(|| {
        Random::new(::av_lib::lot_base_texture_occupant::static_random_seed(
            ::av_lib::lot_base_texture_occupant::local_now(),
            RAND_GEN_SEED_XOR,
        ))
    }))
}

/// Global initializer run at module load, using the current local time.
pub fn global_init() {
    global_init_at(::av_lib::lot_base_texture_occupant::local_now());
}

/// Initializer: zeroes the packed render state, creates the random generator seeded from `now`, `XORed` with the salt only when the Julian day is 0, and empties the vectors.
pub fn global_init_at(now: LocalTime) {
    *PACKED_RENDER_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = [0; 2];
    let seed = ::av_lib::lot_base_texture_occupant::static_random_seed(now, RAND_GEN_SEED_XOR);
    *RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Random::new(seed));
    for v in [
        &K_QUAD_WIDTH,
        &K_TEXTURE_U_INCREMENT_PER_QUAD,
        &K_WATER_SIDE_RIBBON_WIDTH,
        &K_LAND_SIDE_RIBBON_WIDTH,
        &K_WATER_SIDE_RIBBON_WIDTH_VARIATION,
        &K_CONCAVITY_THRESHOLD_ANGLE,
    ] {
        v.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }
    K_LAND_VERTEX_ALPHA.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    K_WATER_VERTEX_ALPHA.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

// ---------------------------------------------------------------- seams

/// The 3D texture binding of the ripples' textures, held in `binding`.
fn binding(b: &TextureBindingRef) -> &::av_scene3d::texture_binding::TextureBindingRef {
    b
}

/// O que `DrawRipple` usa do `DrawContext` (`App`).
pub trait RippleDrawContext {
    /// Checks whether an axis-aligned bounding box (min, max) intersects the view frustum.
    fn is_bounding_box_in_view_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool;
    /// Binds a texture to a stage.
    fn set_texture(&mut self, texture: i32, stage: i32);
    /// Draws primitives of the given type and format from the vertex slice.
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, vertices: &[RippleVertex]) -> bool;
}

/// Returns the animation tick manager from the framework's system services, if available.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_api::services::ctx().try_animation_tick_manager()
}

/// `SL::spMS2` como MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

// ---------------------------------------------------------------- float helpers

/// Sine matching the x86 math library bit for bit.
fn sinf_x86(x: f32) -> f32 {
    framework::x86_libm::sinf(x)
}

/// Arc cosine matching the x86 math library bit for bit.
fn acosf_x86(v: f32) -> f32 {
    framework::x86_libm::acosf(v)
}

/// The inline floor by the magic number: `b = bits((v + -0.5f) + 12582912.0f)`, `b - 0x4b400000`, or
/// `b - 0x4b3fffff` when that one, as a float (cvtdq2ps/cvtsi2ss), equals `v`.
fn floor_magic(v: f32) -> i32 {
    let b = ((v + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let up = b.wrapping_sub(0x4b3f_ffff);
    if up.to_f32_lossy() == v { up } else { b.wrapping_sub(0x4b40_0000) }
}

/// The inline ceiling: `b = bits((v + 0.5f) + 12582912.0f)`, `b - 0x4b400000`, or `b - 0x4b400001`
/// when that one, as a float, equals `v` (lanes 2 and 3 of `ComputeBoundRectsForRipple`).
fn ceil_magic(v: f32) -> i32 {
    let b = ((v + 0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let down = b.wrapping_sub(0x4b40_0001);
    if down.to_f32_lossy() == v { down } else { b.wrapping_sub(0x4b40_0000) }
}

/// Union of two integer rectangles: minimum of the first corners, maximum of the second corners.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    GridRect { x1: a.x1.min(b.x1), y1: a.y1.min(b.y1), x2: a.x2.max(b.x2), y2: a.y2.max(b.y2) }
}

// ---------------------------------------------------------------- tipos

/// Vertex layout: 24 bytes of position, RGBA color in bytes (the last color byte is the alpha) and
/// UV.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct RippleVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
    pub u: f32,
    pub v: f32,
}

impl RippleVertex {
    /// Os 24 bytes como o original os guarda.
    pub fn bytes(&self) -> [u8; 24] {
        let mut b = [0u8; 24];
        b[0..4].copy_from_slice(&self.x.to_le_bytes());
        b[4..8].copy_from_slice(&self.y.to_le_bytes());
        b[8..12].copy_from_slice(&self.z.to_le_bytes());
        b[12..16].copy_from_slice(&self.color);
        b[16..20].copy_from_slice(&self.u.to_le_bytes());
        b[20..24].copy_from_slice(&self.v.to_le_bytes());
        b
    }
}

/// Ripple record; `StartNewRipple` zeroes the whole record.
#[derive(Clone, Debug)]
pub struct TRipple {
    /// A triangle strip (water, land, water, ...).
    pub vertices: Vec<RippleVertex>,
    /// The texture frame.
    pub frame: u32,
    /// Microseconds accumulated in the current frame.
    pub elapsed: u32,
    /// The time each frame is shown for.
    pub frame_duration: u32,
    /// The union of the rectangles, in cells.
    pub bound_rect: GridRect<i32>,
    /// One rectangle per 20 vertices.
    pub rects: Vec<GridRect<i32>>,
    /// A bounding box given as x, sea level and z.
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
}

impl Default for TRipple {
    fn default() -> Self {
        TRipple {
            vertices: Vec::new(),
            frame: 0,
            elapsed: 0,
            frame_duration: 0,
            bound_rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            rects: Vec::new(),
            bbox_min: [0.0; 3],
            bbox_max: [0.0; 3],
        }
    }
}

/// Shore record; `CreateShoreObject` zeroes everything except the ripple list.
#[derive(Clone, Debug)]
pub struct TShore {
    /// The control points of the spline (`GridPoint<f32>`, x and z).
    pub points: Vec<GridPoint<f32>>,
    /// A list of ripples.
    pub ripples: Vec<TRipple>,
    /// The union of the rectangles of the ripples.
    pub rect: GridRect<i32>,
    /// A bounding box.
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
}

impl Default for TShore {
    fn default() -> Self {
        TShore {
            points: Vec::new(),
            ripples: Vec::new(),
            rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            bbox_min: [0.0; 3],
            bbox_max: [0.0; 3],
        }
    }
}

/// Plain-data state of the water-ripple effect. Grouped here so a compile-time assertion
/// can prove the outer struct is `Send + Sync` for the fields that do not hold `Rc` or `Weak`.
pub struct WaterRippleState {
    /// Set when initialization is done.
    pub initialized: bool,
    /// Shadow quality, as read by the update and animation tick (R-O1-10).
    pub shadow_quality: u8,
    /// The city's size in x and z.
    pub size_x: f32,
    pub size_z: f32,
    /// The terrain's cell counts in x and z, and the vertex counts, which are one more than the
    /// cell counts.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    pub vertex_count_x: i32,
    pub vertex_count_z: i32,
    /// A list of shores.
    pub shores: Vec<TShore>,
    /// The zoom level, an index into the tuning vectors.
    pub zoom: i32,
    /// The vertex on the water side, positioned by the spline point computation.
    pub water_vertex: RippleVertex,
    /// The vertex on the land side.
    pub land_vertex: RippleVertex,
    /// Marks the shores for rebuilding; turned on when the terrain is edited.
    pub dirty: bool,
    pub elapsed_time: u32,
    /// The starting alpha of the water vertices and of the land vertices, and their alpha
    /// increments.
    pub water_alpha_start: u8,
    pub land_alpha_start: u8,
    pub water_alpha_step: u8,
    pub land_alpha_step: u8,
    /// How much the width of the water side varies.
    pub width_variation: f32,
    /// The phase of the sine that sets the width, advanced by +0.1 per point.
    pub phase: f32,
    /// The accumulated rectangle of the terrain edits.
    pub edit_rect: GridRect<i32>,
    /// The accumulated area of the edits.
    pub edit_area: u32,
    pub water_vertex_count: i32,
    /// The limits (min x, min z, max x, max z) within which the vertices apply.
    pub bounds: [f32; 4],
}

impl Default for WaterRippleState {
    fn default() -> Self {
        WaterRippleState {
            initialized: false,
            shadow_quality: 0,
            size_x: 0.0,
            size_z: 0.0,
            cell_count_x: 0,
            cell_count_z: 0,
            vertex_count_x: 0,
            vertex_count_z: 0,
            shores: Vec::new(),
            zoom: 0,
            water_vertex: RippleVertex::default(),
            land_vertex: RippleVertex::default(),
            dirty: false,
            elapsed_time: 0,
            water_alpha_start: 0,
            land_alpha_start: 0,
            water_alpha_step: 0,
            land_alpha_step: 0,
            width_variation: 0.0,
            phase: 0.0,
            edit_rect: K_EMPTY_INT_RECT,
            edit_area: 0,
            water_vertex_count: 0,
            bounds: [0.0; 4],
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<WaterRippleState>();
};

/// The water-ripple effect object. It is a 3D view object and also a message target.
/// Unlike the original game, the members that the constructor does not initialize stay zeroed.
pub struct WaterRippleEffect {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): `&self` methods hand the object
    /// out (message target, view object); no `Rc` reaches them. Legacy the interface lookup form too:
    /// the game queries terrain objects through `&dyn` (COM pass 3).
    me: Weak<Self>,
    /// All plain-data state, grouped for Send + Sync proof.
    pub st: RefCell<WaterRippleState>,
    /// The city's terrain. A reference is taken on init and released on shutdown.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The texture binding of the ripples' textures.
    pub binding: RefCell<Option<Rc<TextureBindingRef>>>,
}

impl WaterRippleEffect {
    /// Constructor: zeroes several fields, clears the shores and zoom block, and sets the bounding rectangle to the empty sentinel (`i32::MAX`, `i32::MAX`, `i32::MIN`, `i32::MIN`).
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| WaterRippleEffect {
            me: me.clone(),
            st: RefCell::new(WaterRippleState::default()),
            terrain: RefCell::new(None),
            binding: RefCell::new(None),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSTEWaterRipple vivo") as TargetRef
    }

    /// Reads the sea level from the terrain. A null terrain breaks the original game.
    fn sea_level(&self) -> f32 {
        self.terrain.borrow().as_ref().expect("cSTEWaterRipple +0x28 null (the original breaks)").get_sea_level()
    }

    /// The number of frames in the binding (the count of ids). A null binding breaks the original
    /// game.
    fn binding_frames(&self) -> u32 {
        let b = self.binding.borrow();
        binding(b.as_ref().expect("cSTEWaterRipple +0xe0 null (the original breaks)")).textures().len().trunc::<u32>()
    }

    /// Recomputes a ripple's bounding boxes: resets its rectangle to the empty rectangle and sizes its vertex vector to ceil(n / 20).
    /// Each group of up to 20 vertices contributes its min and max x and z (min computed first). Scaled by 0.0625, minimums are rounded down and maximums rounded up, then merged into the ripple's rectangle.
    /// The box is the rectangle scaled by 16, with y set to the terrain's sea level.
    pub fn compute_bound_rects_for_ripple(&self, r: &mut TRipple) {
        r.bound_rect = K_EMPTY_INT_RECT;
        r.rects.clear();
        let n = r.vertices.len().trunc::<i32>();
        let q = n / 20;
        let segs = i32::from(n != q * 20) + q;
        r.rects.resize(segs.max(0).wrap::<usize>(), GridRect { x1: 0, y1: 0, x2: 0, y2: 0 });
        let mut start = 0i32;
        for i in 0..segs.max(0).wrap::<usize>() {
            let end = if start + 20 > n { n } else { start + 20 };
            let first = r.vertices[start.wrap::<usize>()];
            let (mut minx, mut maxx, mut minz, mut maxz) = (first.x, first.x, first.z, first.z);
            start += 1;
            if start < end {
                for j in start..end {
                    let v = r.vertices[j.wrap::<usize>()];
                    if minx > v.x {
                        minx = v.x;
                    } else if v.x > maxx {
                        maxx = v.x;
                    }
                    if minz > v.z {
                        minz = v.z;
                    } else if v.z > maxz {
                        maxz = v.z;
                    }
                }
                start = end;
            }
            let rect = GridRect {
                x1: floor_magic(minx * 0.0625),
                y1: floor_magic(minz * 0.0625),
                x2: ceil_magic(maxx * 0.0625),
                y2: ceil_magic(maxz * 0.0625),
            };
            r.rects[i] = rect;
            r.bound_rect = union_rect(&r.bound_rect, &rect);
        }
        r.bbox_min[0] = r.bound_rect.x1.to_f32_lossy() * 16.0;
        r.bbox_max[0] = r.bound_rect.x2.to_f32_lossy() * 16.0;
        r.bbox_min[2] = r.bound_rect.y1.to_f32_lossy() * 16.0;
        r.bbox_max[2] = r.bound_rect.y2.to_f32_lossy() * 16.0;
        let sea = self.sea_level();
        r.bbox_min[1] = sea;
        r.bbox_max[1] = sea;
    }

    /// A shore without ripples keeps `kNonIntxRect`. Otherwise its box starts as `kEmptyIntRect` and is joined with the box of each ripple. Each ripple's own box is computed here.
    pub fn compute_bound_rects(&self) {
        let mut st = self.st.borrow_mut();
        for s in st.shores.iter_mut() {
            if s.ripples.is_empty() {
                s.rect = K_NON_INTX_RECT;
            } else {
                s.rect = K_EMPTY_INT_RECT;
                for r in &mut s.ripples {
                    self.compute_bound_rects_for_ripple(r);
                    s.rect = union_rect(&s.rect, &r.bound_rect);
                }
            }
            s.bbox_min[0] = s.rect.x1.to_f32_lossy() * 16.0;
            s.bbox_max[0] = s.rect.x2.to_f32_lossy() * 16.0;
            s.bbox_min[2] = s.rect.y1.to_f32_lossy() * 16.0;
            s.bbox_max[2] = s.rect.y2.to_f32_lossy() * 16.0;
            let sea = self.sea_level();
            s.bbox_min[1] = sea;
            s.bbox_max[1] = sea;
        }
    }

    /// Evaluates a uniform cubic B-spline over the points i..i+3 at `t` and takes the normalized derivative. The water vertex goes to `width + sin(phase) * variation` on one side and the land vertex to `kLandSideRibbonWidth[zoom]` on the other. The phase advances by 0.1 per point. Float operations keep a fixed order.
    pub fn compute_spline_points(&self, shore: &TShore, i: i32, t: f32) {
        let x1 = t;
        let t_sq3 = x1 * 3.0;
        let b1 = (3.0 - t_sq3) * x1 + 3.0;
        let b0 = (((3.0 - x1) * x1 + -3.0) * x1 + 1.0) / 6.0;
        let b1_mid = ((-6.0 + t_sq3) * x1 * x1 + 4.0) / 6.0;
        let b2 = (b1 * x1 + 1.0) / 6.0;
        let t_sq = x1 * x1;
        let b3 = t_sq * x1 / 6.0;
        let d0 = f32::midpoint((2.0 - x1) * x1, -1.0);
        let d_mid_a = 2.0 - t_sq3;
        let d1 = (t_sq3 + -4.0) * x1 * 0.5;
        let d2 = f32::midpoint(d_mid_a * x1, 1.0);
        let d3 = t_sq * 0.5;
        let k = (i as isize).cast_unsigned();
        let p = &shore.points;
        let (p0, p1, p2, p3) = (p[k], p[k + 1], p[k + 2], p[k + 3]);
        let cx = b0 * p0.x + b1_mid * p1.x + b2 * p2.x + b3 * p3.x;
        let sy0 = b0 * p0.y;
        let cz = b1_mid * p1.y + sy0 + b2 * p2.y + b3 * p3.y;
        let dx0 = p0.x * d0;
        let dx = p1.x * d1 + dx0 + p2.x * d2 + p3.x * d3;
        let dz0 = d0 * p0.y;
        let dz1 = d1 * p1.y;
        let dz_sum = dz1 + dz0;
        let dz = d2 * p2.y + dz_sum + d3 * p3.y;
        let inv_len = K_ONE / (dx * dx + dz * dz).sqrt();
        let nx = dx * inv_len;
        let nz = inv_len * dz;
        let (zoom, phase, width_variation, mut water_vertex, mut land_vertex) = {
            let st = self.st.borrow();
            (st.zoom, st.phase, st.width_variation, st.water_vertex, st.land_vertex)
        };
        let zoom_idx = (zoom as isize).cast_unsigned();
        let water_w = lock(&K_WATER_SIDE_RIBBON_WIDTH)[zoom_idx];
        let sin_phase = sinf_x86(phase);
        let offset = sin_phase * width_variation + water_w;
        let land_w = lock(&K_LAND_SIDE_RIBBON_WIDTH)[zoom_idx];
        water_vertex.x = nz * offset + cx;
        water_vertex.z = cz - offset * nx;
        land_vertex.x = cx - nz * land_w;
        land_vertex.z = nx * land_w + cz;
        {
            let mut st = self.st.borrow_mut();
            st.phase = phase + 0.1;
            st.water_vertex = water_vertex;
            st.land_vertex = land_vertex;
        }
    }

    /// If there is no binding, asks the texture-binding factory for one; if that fails, both the binding and the ripple stay null. A current ripple with up to 7 vertices is emptied and reused. Otherwise a zeroed ripple is appended to the end of the list and becomes the current one.
    pub fn start_new_ripple(&self, shore: &mut TShore, ripple: &mut Option<usize>) {
        if self.binding.borrow().is_none() {
            let key = PersistResourceKey { type_id: 0x7ab5_0e44, group_id: 0x891b_0e1a, instance_id: 0xe9a4_4a88 };
            let factory = ::av_api::services::ctx()
                .try_texture_binding_factory_service()
                .expect("cIS3DTextureBindingFactory null (the original breaks)");
            let b = factory.get_binding_by_key(&key);
            if b.is_none() {
                *ripple = None;
            }
            *self.binding.borrow_mut() = b;
        }
        if let Some(i) = *ripple
            && shore.ripples[i].vertices.len() <= 7
        {
            shore.ripples[i].vertices.clear();
            return;
        }
        shore.ripples.push(TRipple::default());
        *ripple = Some(shore.ripples.len() - 1);
    }

    /// Picks a random starting frame from the binding's frames and a random duration between the min and max microseconds per frame, with the accumulated time set to 0. An odd vertex count drops the last vertex. With `steps = min(kAlphaIncrementSteps, n / 4)`, alpha rises from both ends inward, using a per-side start and increment stored as u8 and capped at `kWaterVertexAlpha` / `kLandVertexAlpha` for the zoom.
    pub fn prepare_ripple_for_display(&self, r: &mut TRipple) {
        let frames = self.binding_frames();
        r.frame = with_s_rand_gen(|g| g.random_uint32_uniform(frames));
        let (lo, hi) =
            (K_MIN_MICRO_SECS_PER_FRAME.load(Ordering::Relaxed), K_MAX_MICRO_SECS_PER_FRAME.load(Ordering::Relaxed));
        r.frame_duration = with_s_rand_gen(|g| g.random_sint32_range_uniform(lo, hi)).cast_unsigned();
        r.elapsed = 0;
        let mut n = r.vertices.len().trunc::<i32>();
        if n & 1 != 0 {
            r.vertices.pop();
            n -= 1;
        }
        let half_n = n / 4;
        let alpha_steps = K_ALPHA_INCREMENT_STEPS.load(Ordering::Relaxed);
        let steps = if alpha_steps < half_n { alpha_steps } else { half_n };
        if steps <= 0 {
            return;
        }
        let n2 = steps << 1;
        let (zoom, wa, la, wi, li) = {
            let st = self.st.borrow();
            (st.zoom, st.water_alpha_start, st.land_alpha_start, st.water_alpha_step, st.land_alpha_step)
        };
        let zoom_idx = (zoom as isize).cast_unsigned();
        let wmax = lock(&K_WATER_VERTEX_ALPHA)[zoom_idx];
        let lmax = lock(&K_LAND_VERTEX_ALPHA)[zoom_idx];
        r.vertices[0].color[3] = wa;
        r.vertices[1].color[3] = la;
        if steps != 1 {
            let mut l = la.wrapping_add(li);
            let mut w = wa.wrapping_add(wi);
            let mut k = 0usize;
            let mut c = 2;
            loop {
                let mut wv = wmax;
                let mut lv = lmax;
                if l <= lv {
                    lv = l;
                }
                if w <= wv {
                    wv = w;
                }
                r.vertices[2 + k].color[3] = wv;
                c += 2;
                r.vertices[3 + k].color[3] = lv;
                w = wv.wrapping_add(wi);
                l = lv.wrapping_add(li);
                k += 2;
                if c >= n2 {
                    break;
                }
            }
        }
        let (mut w, mut l) = (wa, la);
        let stop = n - n2;
        let mut m = n;
        loop {
            r.vertices[(m - 1).wrap::<usize>()].color[3] = l;
            r.vertices[(m - 2).wrap::<usize>()].color[3] = w;
            let w2 = w.wrapping_add(wi);
            w = wmax;
            if w2 <= w {
                w = w2;
            }
            m -= 2;
            let l2 = l.wrapping_add(li);
            l = lmax;
            if l2 <= l {
                l = l2;
            }
            if m <= stop {
                break;
            }
        }
    }

    /// Walks the shore's spline in steps of `kSplineEvaluationInterval[zoom]`. When both vertices are within the limits, it starts a ripple (U = 0, water and land). Otherwise it adds the water vertex and then the land vertex, each once that side has moved `kQuadWidth[zoom]` (stored squared) since its last vertex. A ripple is cut at a concave curve, when the angle between directions exceeds `kConcavityThresholdAngle`, or after 1000 quads. Outside the limits, it starts a new ripple. At the end, the last ripple has up to 7 vertices, so it is removed, and every ripple goes through `prepare_ripple_for_display`.
    pub fn create_ripples_for_shore(&self, shore: &mut TShore) {
        let n3 = (shore.points.len().trunc::<i32>()).wrapping_sub(3);
        let mut ripple: Option<usize> = None;
        let (mut w_dz, mut w_dx) = (0f32, 0f32);
        let (mut l_dz, mut l_dx) = (0f32, 0f32);
        let mut seg = 0i32;
        let mut t = 0f32;
        let mut count = 0i32;
        let mut need_new = true;
        let mut do_water = true;
        // x4..x7 of the original: always written before read (need_new starts on).
        let (mut x4, mut x5, mut x6, mut x7) = (0f32, 0f32, 0f32, 0f32);
        while seg < n3 {
            self.compute_spline_points(shore, seg, t);
            let (wx, wz, lx, lz, b) = {
                let st = self.st.borrow();
                (st.water_vertex.x, st.water_vertex.z, st.land_vertex.x, st.land_vertex.z, st.bounds)
            };
            let inside = lx >= b[0]
                && b[2] >= lx
                && lz >= b[1]
                && b[3] >= lz
                && wx >= b[0]
                && b[2] >= wx
                && wz >= b[1]
                && b[3] >= wz;
            if !inside {
                self.start_new_ripple(shore, &mut ripple);
                need_new = true;
            } else if need_new {
                self.start_new_ripple(shore, &mut ripple);
                {
                    let mut st = self.st.borrow_mut();
                    st.land_vertex.u = 0.0;
                    st.water_vertex.u = 0.0;
                }
                let (wv, lv) = {
                    let st = self.st.borrow();
                    (st.water_vertex, st.land_vertex)
                };
                let r = &mut shore.ripples[ripple.expect("StartNewRipple deixa um ripple")];
                r.vertices.push(wv);
                r.vertices.push(lv);
                x4 = wx;
                x5 = wz;
                x6 = lx;
                x7 = lz;
                count = 0;
                need_new = false;
                do_water = true;
            } else {
                let zoom_idx = (self.st.borrow().zoom as isize).cast_unsigned();
                let qw = lock(&K_QUAD_WIDTH)[zoom_idx];
                let ca = lock(&K_CONCAVITY_THRESHOLD_ANGLE)[zoom_idx];
                let mut go_land = !do_water;
                if do_water {
                    let a = x4 - wx;
                    let c = x5 - wz;
                    if a * a + c * c >= qw {
                        let dx = wx - x4;
                        let dz = wz - x5;
                        let inv = K_ONE / (dx * dx + dz * dz).sqrt();
                        let nx = dx * inv;
                        let nz = inv * dz;
                        if count > 0 && acosf_x86(w_dx * nx + w_dz * nz) > ca {
                            need_new = true;
                        } else {
                            let r = &mut shore.ripples[ripple.expect("ripple atual")];
                            r.vertices.push(self.st.borrow().water_vertex);
                            x4 = wx;
                            x5 = wz;
                            w_dz = nz;
                            w_dx = nx;
                            do_water = false;
                            go_land = true;
                        }
                    }
                }
                if go_land {
                    let a = x6 - lx;
                    let c = x7 - lz;
                    if a * a + c * c >= qw {
                        let dx = lx - x6;
                        let dz = lz - x7;
                        let inv = K_ONE / (dx * dx + dz * dz).sqrt();
                        let nx = dx * inv;
                        let nz = inv * dz;
                        if count > 0 && acosf_x86(l_dx * nx + l_dz * nz) > ca {
                            need_new = true;
                        } else {
                            let r = &mut shore.ripples[ripple.expect("ripple atual")];
                            r.vertices.push(self.st.borrow().land_vertex);
                            x6 = lx;
                            x7 = lz;
                            let tu = lock(&K_TEXTURE_U_INCREMENT_PER_QUAD)[zoom_idx];
                            {
                                let mut st = self.st.borrow_mut();
                                st.water_vertex.u += tu;
                                st.land_vertex.u += tu;
                            }
                            if count > 999 {
                                need_new = true;
                            }
                            count += 1;
                            l_dz = nz;
                            l_dx = nx;
                            do_water = true;
                        }
                    }
                }
            }
            let zoom_step_idx = (self.st.borrow().zoom as isize).cast_unsigned();
            let t2 = t + lock(&K_SPLINE_EVALUATION_INTERVAL)[zoom_step_idx];
            if t2 >= 1.0 {
                let k = floor_magic(t2);
                seg = seg.wrapping_add(k);
                t = t2 - k.to_f32_lossy();
            } else {
                t = t2;
            }
        }
        if let Some(last) = shore.ripples.last()
            && last.vertices.len() <= 7
        {
            shore.ripples.pop();
        }
        for r in &mut shore.ripples {
            self.prepare_ripple_for_display(r);
        }
    }

    /// Appends a zeroed shore. For each vertex index in the deque, adds the point `((i % 68) * 16, (i / 68) * 16)`, using signed division.
    pub fn create_shore_object(&self, cells: &VecDeque<i32>) {
        let vertex_count_x = self.st.borrow().vertex_count_x;
        let mut st = self.st.borrow_mut();
        st.shores.push(TShore::default());
        let last = st.shores.last_mut().expect("acabou de entrar");
        for &c in cells {
            let y = c / vertex_count_x;
            let x = (c % vertex_count_x).to_f32_lossy() * 16.0;
            last.points.push(GridPoint { x, y: y.to_f32_lossy() * 16.0 });
        }
    }

    /// Once the accumulated time passes the duration, advances the frame and draws a new duration between the min and max. Resets the accumulated time to zero. After the binding's last frame, returns to frame 0.
    pub fn tick_ripple(&self, r: &mut TRipple, dt: u32) {
        let e = dt.wrapping_add(r.elapsed);
        r.elapsed = e;
        if e < r.frame_duration {
            return;
        }
        r.frame = r.frame.wrapping_add(1);
        let (lo, hi) =
            (K_MIN_MICRO_SECS_PER_FRAME.load(Ordering::Relaxed), K_MAX_MICRO_SECS_PER_FRAME.load(Ordering::Relaxed));
        r.frame_duration = with_s_rand_gen(|g| g.random_sint32_range_uniform(lo, hi)).cast_unsigned();
        r.elapsed = 0;
        if r.frame < self.binding_frames() {
            return;
        }
        r.frame = 0;
    }

    /// Returns false if the rectangle lies outside the ripple's overall bounds. Otherwise returns true when any of the ripple's rectangles touches the given one.
    pub fn intersects_ripple(&self, rect: &GridRect<i32>, r: &TRipple) -> bool {
        let b = &r.bound_rect;
        if b.x2 < rect.x1 || b.x1 > rect.x2 || b.y2 < rect.y1 || b.y1 > rect.y2 {
            return false;
        }
        r.rects.iter().any(|q| q.x2 >= rect.x1 && q.x1 <= rect.x2 && q.y2 >= rect.y1 && q.y1 <= rect.y2)
    }

    /// In each shore whose bounds touch the rectangle, removes the ripples that it touches, in list order. Returns true if any were removed.
    pub fn intersects_ripples(&self, rect: &GridRect<i32>) -> bool {
        let mut hit = false;
        let mut st = self.st.borrow_mut();
        for s in st.shores.iter_mut() {
            let sr = s.rect;
            if sr.x2 >= rect.x1 && sr.x1 <= rect.x2 && sr.y2 >= rect.y1 && sr.y1 <= rect.y2 {
                s.ripples.retain(|r| {
                    let x = self.intersects_ripple(rect, r);
                    hit |= x;
                    !x
                });
            }
        }
        hit
    }

    /// The rectangle is built from the two message data values: x1 << 16 | x2 and y1 << 16 | y2. Only a positive area is accumulated, and the test runs only once the accumulated area passes `kTerrainUpdateAreaThreshold`, at which point the accumulator resets. If a ripple was erased, the test succeeds. Otherwise, unless the flag is already set, the union of the accumulated cells is checked against 401; reaching it sets the flag and resets the union count.
    pub fn do_on_terrain_edit(&self, msg: &dyn Message2) {
        let d1 = msg.get_data(1).trunc::<u32>();
        let x2 = (d1 & 0xffff).cast_signed();
        let x1 = (d1 >> 16).cast_signed();
        let d2 = msg.get_data(2).trunc::<u32>();
        let y2 = (d2 & 0xffff).cast_signed();
        let y1 = (d2 >> 16).cast_signed();
        let rect = GridRect { x1, y1, x2, y2 };
        let area = (x2 - x1).wrapping_mul(y2 - y1);
        if area <= 0 {
            return;
        }
        let acc = (area.cast_unsigned()).wrapping_add(self.st.borrow().edit_area);
        self.st.borrow_mut().edit_area = acc;
        if acc <= K_TERRAIN_UPDATE_AREA_THRESHOLD.load(Ordering::Relaxed) {
            return;
        }
        self.st.borrow_mut().edit_area = 0;
        if !self.intersects_ripples(&rect) {
            if self.st.borrow().dirty {
                return;
            }
            let u = union_rect(&self.st.borrow().edit_rect, &rect);
            self.st.borrow_mut().edit_rect = u;
            if u.y2.wrapping_sub(u.y1).wrapping_mul(u.x2.wrapping_sub(u.x1)) < 401 {
                return;
            }
        }
        self.st.borrow_mut().dirty = true;
        self.st.borrow_mut().elapsed_time = 0;
    }

    /// Without a binding, draws nothing and returns false. If the box lies outside the frustum, returns false. Otherwise sets the texture to the current frame's id and draws the vertices as 7-type primitives with 10 entries, returning the draw call's result.
    pub fn draw_ripple(&self, r: &TRipple, dc: &mut dyn RippleDrawContext) -> bool {
        let Some(b) = self.binding.borrow().clone() else { return false };
        if !dc.is_bounding_box_in_view_frustum(&r.bbox_min, &r.bbox_max) {
            return false;
        }
        // The driver's texture id for the frame.
        let tex = binding(&b).texture(r.frame as usize).cast_signed();
        dc.set_texture(tex, 0);
        dc.draw_prims(7, 10, r.vertices.len().trunc::<u32>(), &r.vertices)
    }

    /// Looks up the tuning exemplar (0x6534284a, 0x88cd66e9, 2) in the resource manager and applies it. Returns true when the exemplar was found.
    pub fn read_tuning_parameters() -> bool {
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x88cd_66e9, instance_id: 2 };
        let Some(ex) = av_iface::sl::get_resource::<dyn ResExemplarInterface>(&key) else { return false };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original breaks)");
        Self::apply_tuning(&*h);
        true
    }

    /// Reads the tuning values from the property holder. `kMinShoreSizeForPlacement` is at least 2. `kSplineEvaluationInterval` is width * 0.015625, and `kQuadWidth` is stored squared. The min and max microseconds per frame are 0.7 and 1.3 times `kMicroSecsPerFrame`, with a floor applied. Angles are converted from degrees to radians with 0.017453292. The loops copy only the entries that exist, so a shorter vector is never written past its end.
    pub fn apply_tuning(h: &dyn PropertyHolderInterface) {
        let mut b = K_B_RIPPLES_ENABLED.load(Ordering::Relaxed);
        prop_bool(h, 0x491c_9c00, &mut b);
        K_B_RIPPLES_ENABLED.store(b, Ordering::Relaxed);
        let mut m = K_MIN_SHORE_SIZE_FOR_PLACEMENT.load(Ordering::Relaxed);
        prop_u32(h, 0x491c_9c01, &mut m);
        if m <= 1 {
            m = 2;
        }
        K_MIN_SHORE_SIZE_FOR_PLACEMENT.store(m, Ordering::Relaxed);
        prop_vec_f32(h, 0x491c_9c02, &mut lock(&K_QUAD_WIDTH));
        {
            let mut qw = lock(&K_QUAD_WIDTH);
            let mut sei = lock(&K_SPLINE_EVALUATION_INTERVAL);
            for i in 0..5.min(qw.len()) {
                sei[i] = qw[i] * 0.015625;
                qw[i] = qw[i] * qw[i];
            }
        }
        let mut ht = f32::from_bits(K_LAND_VERTEX_HT_ABOVE_SEA_LEVEL.load(Ordering::Relaxed));
        prop_f32(h, 0x491c_9c03, &mut ht);
        K_LAND_VERTEX_HT_ABOVE_SEA_LEVEL.store(ht.to_bits(), Ordering::Relaxed);
        prop_vec_f32(h, 0x491c_9c04, &mut lock(&K_TEXTURE_U_INCREMENT_PER_QUAD));
        prop_vec_f32(h, 0x491c_9c05, &mut lock(&K_WATER_SIDE_RIBBON_WIDTH));
        prop_vec_f32(h, 0x491c_9c06, &mut lock(&K_LAND_SIDE_RIBBON_WIDTH));
        let mut us = K_MICRO_SECS_PER_FRAME.load(Ordering::Relaxed);
        prop_u32(h, 0x491c_9c07, &mut us);
        K_MICRO_SECS_PER_FRAME.store(us, Ordering::Relaxed);
        let micro_secs = us.to_f32_lossy();
        K_MIN_MICRO_SECS_PER_FRAME.store(floor_magic(0.7f32 * micro_secs), Ordering::Relaxed);
        K_MAX_MICRO_SECS_PER_FRAME.store(floor_magic(micro_secs * 1.3f32), Ordering::Relaxed);
        prop_vec_u8(h, 0x491c_9c08, &mut lock(&K_LAND_VERTEX_ALPHA));
        prop_vec_u8(h, 0x491c_9c09, &mut lock(&K_WATER_VERTEX_ALPHA));
        prop_vec_f32(h, 0x491c_9c0a, &mut lock(&K_WATER_SIDE_RIBBON_WIDTH_VARIATION));
        prop_vec_f32(h, 0x491c_9c0b, &mut lock(&K_CONCAVITY_THRESHOLD_ANGLE));
        {
            let mut ca = lock(&K_CONCAVITY_THRESHOLD_ANGLE);
            for i in 0..5.min(ca.len()) {
                ca[i] *= 0.017453292f32;
            }
        }
        let mut th = K_TERRAIN_UPDATE_AREA_THRESHOLD.load(Ordering::Relaxed);
        prop_u32(h, 0x491c_9c0c, &mut th);
        K_TERRAIN_UPDATE_AREA_THRESHOLD.store(th, Ordering::Relaxed);
        let mut st = K_ALPHA_INCREMENT_STEPS.load(Ordering::Relaxed).cast_unsigned();
        prop_u32(h, 0x491c_9c0d, &mut st);
        K_ALPHA_INCREMENT_STEPS.store(st.cast_signed(), Ordering::Relaxed);
    }

    /// Clears the initialised flag. Always returns true.
    pub fn static_shutdown(_p: *mut c_void) -> bool {
        if !B_INITED.load(Ordering::Relaxed) {
            return true;
        }
        B_INITED.store(false, Ordering::Relaxed);
        true
    }

    /// Runs once only. Sets the initialised flag, registers the static shutdown with the game service (without a null check), and reads the tuning.
    pub fn static_init() -> bool {
        if B_INITED.load(Ordering::Relaxed) {
            return true;
        }
        B_INITED.store(true, Ordering::Relaxed);
        let app = ctx().sc4();
        app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        Self::read_tuning_parameters();
        true
    }

    /// Runs once; returns false on later calls. Calls the static init if needed. Sets the city's size and limits (0.2 and size - 0.2). Takes a reference to the terrain and sets the cell counts for X and Z, plus one for each. Creates the vertex models: colour 0xffffff, y at sea level and at sea level plus `kLandVertexHtAboveSeaLevel`, with v set to 1 and 0. Reads the zoom from the view utilities. Registers as a tickable at priority 0xc0 and subscribes to the two notifications on the message service.
    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return false;
        }
        if !B_INITED.load(Ordering::Relaxed) {
            Self::static_init();
        }
        let city = ctx().city();
        let sx = city.size_x();
        let sz = city.size_z();
        let terrain = city.get_terrain().expect("GetTerrain null (the original breaks in AddRef)");
        *self.terrain.borrow_mut() = Some(terrain.clone());
        let cx = terrain.cell_count_x();
        let cz = terrain.cell_count_z();
        let sea = terrain.get_sea_level();
        let zoom = ctx().try_view_utilities().map(|vu| vu.zoom());
        {
            let mut st = self.st.borrow_mut();
            st.initialized = true;
            st.size_x = sx;
            st.size_z = sz;
            st.bounds = [0.2, 0.2, -0.2f32 + sx, sz + -0.2f32];
            st.cell_count_x = cx;
            st.cell_count_z = cz;
            st.vertex_count_x = cx.wrapping_add(1);
            st.vertex_count_z = cz.wrapping_add(1);
            st.water_vertex.color[0] = 0xff;
            st.water_vertex.color[1] = 0xff;
            st.water_vertex.color[2] = 0xff;
            st.water_vertex.y = sea;
            st.water_vertex.v = 1.0;
            st.land_vertex.color[0] = 0xff;
            st.land_vertex.color[1] = 0xff;
            st.land_vertex.color[2] = 0xff;
            st.land_vertex.y = sea + f32::from_bits(K_LAND_VERTEX_HT_ABOVE_SEA_LEVEL.load(Ordering::Relaxed));
            st.land_vertex.v = 0.0;
            // Reads from the view utilities only when they are present.
            if let Some(z) = zoom {
                st.zoom = z;
            }
        }
        let target = self.target();
        if let Some(atm) = sl_atm() {
            atm.add_tickable_object(Some(&target), TICK_PRIORITY);
        }
        if let Some(ms2) = ms2() {
            SUBSCRIPTIONS.add(&*ms2, &target);
        }
        true
    }

    /// Removes the notifications from the message service and the tickable from the ATM. Releases the terrain and the binding.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        let target = self.target();
        if let Some(ms2) = ms2() {
            SUBSCRIPTIONS.remove(&*ms2, &target);
        }
        if let Some(atm) = sl_atm() {
            atm.remove_tickable_object(Some(&target), TICK_PRIORITY);
        }
        let t = self.terrain.borrow_mut().take();
        drop(t);
        let b = self.binding.borrow_mut().take();
        drop(b);
        true
    }
}

/// Tipo da mensagem de tick do `SL::ATM()` (`DoMessage`, `case -2035478290`).
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;

use framework::x86::cvttss2si;

/// The terrain behind the ripple's terrain handle, as the struct: shore detection uses terrain
/// methods the interface does not carry.
fn terrain_struct(t: &Rc<dyn TerrainInterface>) -> Rc<crate::terrain::Terrain> {
    crate::terrain::Terrain::concrete(t).expect("the water ripple's terrain is this crate's terrain")
}

impl WaterRippleEffect {
    /// When ripples are on, resets the counters and sets the water vertex count, then detects the shore vertices. For each vertex, if it is on an edge and not yet marked, takes the whole edge as a shore, marked with 1. A shore is kept only if it has more than `kMinShoreSizeForPlacement` vertices. At the end, the mark 1 is cleared.
    pub fn detect_shores(&self) {
        if !K_B_RIPPLES_ENABLED.load(Ordering::Relaxed) {
            return;
        }
        self.st.borrow_mut().edit_area = 0;
        let t = self.terrain.borrow().clone().expect("cSTEWaterRipple +0x28 null (the original breaks)");
        self.st.borrow_mut().water_vertex_count = t.number_of_water_vertices();
        let terrain_st = terrain_struct(&t);
        terrain_st.detect_shore_vertices();
        let (vertex_count_z, vertex_count_x) = {
            let st = self.st.borrow();
            (st.vertex_count_z, st.vertex_count_x)
        };
        let mut dq: VecDeque<i32> = VecDeque::new();
        let mut z = 0i32;
        while z < vertex_count_z {
            let base = vertex_count_x.wrapping_mul(z);
            let mut x = 0i32;
            while x < vertex_count_x {
                let i = base.wrapping_add(x);
                let flags = terrain_st.vertices.borrow()[i.wrap::<usize>()].flags;
                if flags & 0x11 == 16 {
                    dq.clear();
                    terrain_st.get_shore_starting_at_vert(i, &mut dq, 1);
                    if dq.len() as u64 > u64::from(K_MIN_SHORE_SIZE_FOR_PLACEMENT.load(Ordering::Relaxed)) {
                        self.create_shore_object(&dq);
                    }
                }
                x += 1;
            }
            z += 1;
        }
        terrain_st.clear_vertex_property_flags_all(1);
    }

    /// Empties the shores. The original empties them from the end to the start: the ripples list and
    /// the points of each shore, then resets the end to the beginning. No visible effect of order.
    fn destroy_shores(&self) {
        self.st.borrow_mut().shores.clear();
    }

    /// When the flag is on, turns it off, empties the shores and detects them again. For each zoom level, the initial alpha is alpha * 0.1 and the increment is alpha * 0.9 / `kAlphaIncrementSteps` (at least 1), for both water and land. The water side's variation offset is variation * width, and the phase resets to 0. Model vertex alphas are set for land and water. Each shore's list is emptied and refilled by `create_ripples_for_shore`. At the end, bounds are computed. `kAlphaIncrementSteps` is stored as an integer and converted to float here.
    pub fn create_ripples(&self) {
        let dirty = self.st.borrow().dirty;
        if dirty {
            self.st.borrow_mut().dirty = false;
            self.destroy_shores();
            self.detect_shores();
        }
        let z = self.st.borrow().zoom.wrap::<usize>();
        // A mod that omits or shortens a tuning property leaves a table without this zoom level: no ripples then.
        let (Some(wa), Some(la), Some(var), Some(wid)) = (
            lock(&K_WATER_VERTEX_ALPHA).get(z).copied(),
            lock(&K_LAND_VERTEX_ALPHA).get(z).copied(),
            lock(&K_WATER_SIDE_RIBBON_WIDTH_VARIATION).get(z).copied(),
            lock(&K_WATER_SIDE_RIBBON_WIDTH).get(z).copied(),
        ) else {
            return;
        };
        let start_scale = f32::from(wa) * 0.9f32;
        let steps_f = K_ALPHA_INCREMENT_STEPS.load(Ordering::Relaxed).to_f32_lossy();
        let mut water_step = cvttss2si(start_scale / steps_f).trunc::<u8>();
        if water_step == 0 {
            water_step = 1;
        }
        let mut land_step = cvttss2si(f32::from(la) * 0.9f32 / steps_f).trunc::<u8>();
        if land_step == 0 {
            land_step = 1;
        }
        {
            let mut st = self.st.borrow_mut();
            st.water_alpha_start = cvttss2si(f32::from(wa) * 0.1f32).trunc::<u8>();
            st.land_alpha_start = cvttss2si(f32::from(la) * 0.1f32).trunc::<u8>();
            st.water_alpha_step = water_step;
            st.land_alpha_step = land_step;
            st.width_variation = var * wid;
            st.phase = 0.0;
            st.land_vertex.color[3] = la;
            st.water_vertex.color[3] = wa;
        }
        // Temp-move each shore out before calling create_ripples_for_shore, which also borrows
        // self.st, to avoid a double borrow of the state RefCell.
        let n = self.st.borrow().shores.len();
        for i in 0..n {
            let mut shore = {
                let mut st = self.st.borrow_mut();
                st.shores[i].ripples.clear();
                std::mem::take(&mut st.shores[i])
            };
            self.create_ripples_for_shore(&mut shore);
            self.st.borrow_mut().shores[i] = shore;
        }
        self.compute_bound_rects();
    }

    /// Only runs after the first update. Until the flag is set, if the water vertex count passes the stored count plus kMin² / 10 (unsigned), it sets the flag and resets the counter. While the flag is set, the counter grows by dt. Once it passes 2000000, the flag is cleared, shores are emptied and detected again, and ripples are recreated. Then every ripple is ticked with dt, shore by shore, in list order.
    pub fn do_animation_tick(&self, dt: u32) {
        if self.st.borrow().shadow_quality == 0 {
            return;
        }
        let elapsed;
        if self.st.borrow().dirty {
            elapsed = Some(self.st.borrow().elapsed_time.wrapping_add(dt));
        } else {
            let t = self.terrain.borrow().clone().expect("cSTEWaterRipple +0x28 null (the original breaks)");
            let water_count = t.number_of_water_vertices().cast_unsigned();
            let k = K_MIN_SHORE_SIZE_FOR_PLACEMENT.load(Ordering::Relaxed);
            if water_count > (self.st.borrow().water_vertex_count.cast_unsigned()).wrapping_add(k.wrapping_mul(k) / 10)
            {
                self.st.borrow_mut().dirty = true;
                elapsed = Some(0u32);
            } else {
                elapsed = None;
            }
        }
        if let Some(elapsed) = elapsed {
            self.st.borrow_mut().elapsed_time = elapsed;
            if elapsed >= 2_000_001 {
                self.st.borrow_mut().dirty = false;
                self.destroy_shores();
                self.detect_shores();
                self.create_ripples();
            }
        }
        let mut st = self.st.borrow_mut();
        for s in st.shores.iter_mut() {
            for r in &mut s.ripples {
                self.tick_ripple(r, dt);
            }
        }
    }
}

impl Drop for WaterRippleEffect {
    /// Empty. The fields are dropped automatically.
    fn drop(&mut self) {}
}

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_f32;
use framework::cast::*;

/// If the property is absent, the vector is left unchanged. Otherwise it is filled with the holder's float values, one per entry in its count.
fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.float32_values();
    true
}

/// Same as the float version, but reads u8 values.
fn prop_vec_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u8>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.uint8_values();
    true
}

impl Object for WaterRippleEffect {
    // AddRef and Release do not change any count. The base class's reference handling has no side effect here.
    framework::interfaces! { WaterRippleEffect {
        dyn MessageTarget2Interface,
        dyn Object,
    } }
}

impl WaterRippleEffect {
    /// On the first call, detects shores and creates ripples. If there are no shores, or render property 3 is off, returns true. Otherwise packs the render state once with fixed parameters, sets it, and resets the model-view transform. A new zoom is stored and recreates the ripples. Each shore with ripples whose box is inside the frustum draws its ripples in list order, ignoring each draw result. Returns true.
    pub fn update_with(&self, dc: &mut dyn WaterRippleDrawContext) -> bool {
        if self.st.borrow().shadow_quality == 0 {
            self.st.borrow_mut().shadow_quality = 1;
            self.detect_shores();
            self.create_ripples();
        }
        if self.st.borrow().shores.is_empty() || !dc.render_property_bool(3) {
            return true;
        }
        let rs = {
            let mut g = lock(&PACKED_RENDER_STATE);
            if !B_RENDER_STATE_OBJECT_INITED.load(Ordering::Relaxed) {
                let mut p = ::av_scene3d::packed_render_state::PackedRenderStateBits { state: g[0], mask: g[1] };
                p.pack_render_state(true, false, true, false, true, 1, true, 3, 4, 5, -1, -1.0, 1, -1);
                *g = [p.state, p.mask];
                B_RENDER_STATE_OBJECT_INITED.store(true, Ordering::Relaxed);
            }
            *g
        };
        dc.set_render_state(rs);
        dc.reset_model_view_transform();
        let zoom = dc.zoom();
        if zoom != self.st.borrow().zoom {
            self.st.borrow_mut().zoom = zoom;
            self.create_ripples();
        }
        let st = self.st.borrow();
        for shore in st.shores.iter() {
            if shore.ripples.is_empty() {
                continue;
            }
            if !dc.is_bounding_box_in_view_frustum(&shore.bbox_min, &shore.bbox_max) {
                continue;
            }
            for r in &shore.ripples {
                self.draw_ripple(r, dc.as_ripple());
            }
        }
        true
    }
}

/// What Update uses of `DrawContext` beyond `DrawRipple`'s calls.
pub trait WaterRippleDrawContext: RippleDrawContext {
    /// Returns the boolean value of render property `i`.
    fn render_property_bool(&self, i: u32) -> bool;
    fn set_render_state(&mut self, rs: [u32; 2]);
    fn reset_model_view_transform(&mut self);
    /// The zoom, read directly from the draw context.
    fn zoom(&self) -> i32;
    /// The upcast `DrawRipple` takes.
    fn as_ripple(&mut self) -> &mut dyn RippleDrawContext;
}

impl RippleDrawContext for &::av_scene3d::draw_context::DrawContext {
    /// Forwards to the view utilities' frustum test, without a null check.
    fn is_bounding_box_in_view_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        let vu =
            self.view_utilities.borrow().clone().expect("SC4DrawContext+0x28 null (the original does not test it)");
        vu.view_utilities()
            .expect("SC4DrawContext +0x28 is the cSC43DRender's SC4ViewUtilities")
            .is_bounding_box_in_view_frustum(min, max)
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, texture, stage);
    }
    /// Always returns true, because the driver's array draw returns nothing.
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, vertices: &[RippleVertex]) -> bool {
        // SAFETY: the vertices outlive the draw, which reads them right away.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::draw_prims_buffer(
                self,
                prim,
                format,
                count,
                vertices.as_ptr().cast::<u8>(),
            );
        };
        true
    }
}

impl WaterRippleDrawContext for &::av_scene3d::draw_context::DrawContext {
    fn render_property_bool(&self, i: u32) -> bool {
        self.render_properties.borrow().clone().expect("SC4DrawContext +0x50 (not checked)").bool_value(i)
    }
    fn set_render_state(&mut self, rs: [u32; 2]) {
        let s = ::av_scene3d::packed_render_state::PackedRenderStateBits { state: rs[0], mask: rs[1] };
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, &s);
    }
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    fn zoom(&self) -> i32 {
        self.view_params.get()[4].cast_signed()
    }
    fn as_ripple(&mut self) -> &mut dyn RippleDrawContext {
        self
    }
}

impl ViewObject3DInterface for WaterRippleEffect {
    /// Forwards to [`WaterRippleEffect::update_with`] through the shared [`WaterRippleDrawContext`] view of the context.
    fn update(&self, draw_context: &DrawContext) -> bool {
        let mut r = draw_context;
        self.update_with(&mut r)
    }
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        // Picking is not supported here. Ignores its arguments and returns false.
        false
    }
}

impl MessageTarget2Interface for WaterRippleEffect {
    /// The tick message (0x86ad10ee) calls `do_animation_tick` with the message's second data value. The terrain-edit message (0x278e6003) calls `do_on_terrain_edit`. Message 0x89171496 empties the shores, detects them again, and recreates the ripples. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            // GetData2: the elapsed milliseconds (not in the catalog's payload yet)
            msg::AnimationTick(_) => self.do_animation_tick(msg.get_data(2).trunc::<u32>()),
            msg::TerrainEditA(_) => self.do_on_terrain_edit(&**msg),
            msg::TerrainEditB(_) => {
                self.destroy_shores();
                self.detect_shores();
                self.create_ripples();
            }
            _ => {}
        });
        true
    }
}

#[cfg(test)]
mod tests_ripples;
