//! Exists only in Avenue, for speed (docs/ARCHITECTURE.md "Where 1:1 applies": plumbing below the
//! graphics driver, with no original counterpart): the retained static scene. The draws recorded
//! between [`Renderer::begin_static_scene_capture`] and [`Renderer::end_static_scene_capture`] are
//! drawn as usual and also kept, in VRAM, as one vertex buffer, one block-index buffer, one index
//! buffer and one state-block storage array. A scene keeps only what its replay reads: the vertices
//! an index names, 16-bit indices relative to each draw's base vertex, and one state block per
//! distinct state. [`Renderer::replay_static_scene`] then draws the same scene from another camera
//! without touching the CPU-side models: the shader's camera override (`CameraOverride` in
//! shader.wgsl) takes every vertex through `delta_view * modelview` and the new projection,
//! `delta_view = new_view * inverse(capture_view)`.
//!
//! Up to [`MAX_RETAINED_SLOTS`] scenes stay resident at once, each under a caller-chosen slot key
//! (the renderer keys them by camera mode, zoom and rotation, so every classic zoom level stays in
//! VRAM and a zoom back is a replay). Past [`MAX_RETAINED_TOTAL_BYTES`] or the slot count, the
//! least recently captured or replayed slot is evicted. The unkeyed methods use slot 0.
//!
//! Replay never happens in deterministic runs or inside a readback scope (F5, region thumbnails,
//! snapshots): those always draw the game's own draws, the original's pixels. Every scene is
//! dropped whenever what they refer to may have changed (a new context, a new target size or scale,
//! other mod shaders, a lost device); a dropped texture drops only the scenes sampling it.

use super::{
    BLOCK_WORDS, COLOR_FORMAT, CanonicalVertex, DEPTH_FORMAT, DrawClass, Op, PipelineKey, Renderer, SamplerKey,
};
use framework::cast::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

/// A 4x4 matrix as the WGSL `mat4x4<f32>` it becomes: four columns (GL's column-major order).
pub type Mat4 = [[f32; 4]; 4];

/// The most VRAM a retained scene may take (vertices, block indices, indices, state blocks): a
/// larger capture is declined (`end_static_scene_capture` answers false) instead of growing.
/// 384 MB: a dense 2 km city captured whole at the closest zoom measures about 80 MB, so only a
/// much larger city reaches it.
pub const MAX_RETAINED_BYTES: u64 = 384 << 20;

/// The most VRAM all retained scenes may take together; a new scene evicts the least recently
/// used ones until it fits. 1024 MB: holds all classic zooms plus Free/Orthographic 3D camera
/// zoom and rotation slots simultaneously without LRU thrashing.
pub const MAX_RETAINED_TOTAL_BYTES: u64 = 1024 << 20;

/// The most scenes retained at once (classic zooms plus Free/Orthographic 3D zoom/rotation
/// slots, and the parts of a scene the renderer split into tiles); a new one past it evicts the
/// least recently used. 96: five zooms' split scenes (up to 18 parts each) side by side; the
/// byte budget ([`MAX_RETAINED_TOTAL_BYTES`]) bounds what they hold together.
pub const MAX_RETAINED_SLOTS: usize = 96;

/// The most region-tile scenes (the neighbouring cities of the region, each drawn by the same terrain engine in
/// its own local frame and captured once per zoom, rotation and day/night) retained at once. They form a pool of
/// their own: the cap above counts only the city's slots, region-tile scenes count against
/// [`MAX_RETAINED_TOTAL_BYTES`], and a new scene of either kind evicts region-tile scenes first.
pub const MAX_REGION_TILE_SLOTS: usize = 48;

/// The tag in bits 40..48 of every region-tile slot key. City slot keys stay below bit 24 and the keys of the
/// parts of a split city scene below bit 29, so a region-tile key can never be mistaken for either.
pub const REGION_TILE_TAG: u64 = 0xB7 << 40;

/// The mask of the tag bits of [`REGION_TILE_TAG`]: every bit from 40 up, so a key with stray high bits is no tile.
const REGION_TILE_TAG_MASK: u64 = !0 << 40;

/// The slot key of a region tile: [`REGION_TILE_TAG`] `| tile << 16 | zoom << 8 | night << 7 | rotation`, with
/// `tile` the low 16 bits of the tile's id in the region, `rotation` 0 to 3 and `night` a flag.
#[must_use]
pub fn region_tile_slot_key(tile: u32, zoom: u8, rotation: u8, night: bool) -> u64 {
    REGION_TILE_TAG
        | (u64::from(tile & 0xFFFF) << 16)
        | (u64::from(zoom) << 8)
        | (u64::from(night) << 7)
        | u64::from(rotation & 3)
}

/// Whether `key` is a region-tile slot ([`region_tile_slot_key`]); every other key is a city slot.
#[must_use]
pub fn is_region_tile_slot(key: u64) -> bool {
    key & REGION_TILE_TAG_MASK == REGION_TILE_TAG
}

/// The VRAM all retained scenes may take: `override_mb` (a positive number of megabytes) or
/// [`MAX_RETAINED_TOTAL_BYTES`].
pub fn retained_total_budget(override_mb: Option<&str>) -> u64 {
    override_mb
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&mb| mb > 0)
        .map_or(MAX_RETAINED_TOTAL_BYTES, |mb| mb.saturating_mul(1 << 20))
}

/// The VRAM one retained scene may take under a total budget of `total` bytes.
pub fn retained_scene_cap(total: u64) -> u64 {
    MAX_RETAINED_BYTES.min(total)
}

/// [`retained_total_budget`] of this run: the `AVENUE_RETAINED_MAX_MB` environment variable.
pub fn total_budget() -> u64 {
    static BUDGET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| retained_total_budget(std::env::var("AVENUE_RETAINED_MAX_MB").ok().as_deref()))
}

/// How a capture is taken ([`Renderer::begin_static_scene_capture_slot_with`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaticCaptureOptions {
    /// The captured draws are only kept, never drawn into the target: a scene built ahead of
    /// time (while the city loads) leaves the screen as it is.
    pub offscreen: bool,
    /// The most bytes the scene may take; past it the capture is declined (`OverCap`).
    pub max_bytes: u64,
}

impl Default for StaticCaptureOptions {
    fn default() -> Self {
        Self { offscreen: false, max_bytes: retained_scene_cap(total_budget()) }
    }
}

/// Set by the render thread the moment a capture passes its byte cap, so the thread recording the
/// scene can stop at once instead of drawing the rest of a scene that will be declined anyway.
static CAPTURE_OVER_CAP: AtomicBool = AtomicBool::new(false);

/// Whether the capture in progress has already passed its byte cap (and will be declined).
pub fn capture_over_cap() -> bool {
    CAPTURE_OVER_CAP.load(Ordering::Relaxed)
}

/// Clears [`capture_over_cap`]; the recording thread calls it before it begins a capture.
pub fn reset_capture_over_cap() {
    CAPTURE_OVER_CAP.store(false, Ordering::Relaxed);
}

/// Raises [`capture_over_cap`].
fn signal_capture_over_cap() {
    CAPTURE_OVER_CAP.store(true, Ordering::Relaxed);
}

/// The slot of the unkeyed API ([`Renderer::begin_static_scene_capture`] and the others).
pub const DEFAULT_SLOT: u64 = 0;

/// Replays between two `retained-replay` summary lines (`AVENUE_FRAME_LOG=1`).
const REPLAY_LOG_EVERY: u32 = 120;

/// Why a capture was not retained (the `retained-capture` frame-log line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFailReason {
    /// Over [`MAX_RETAINED_BYTES`].
    OverCap,
    /// A clear between the scene's draws.
    MidClear,
    /// Inside a readback scope (F5, thumbnails, snapshots) or a deterministic run.
    Readback,
    /// The back buffer size or render scale changed during the capture.
    TargetChanged,
    /// No draw was captured.
    Empty,
    /// The capture view cannot be inverted.
    SingularView,
    /// A texture the scene samples was dropped.
    MissingTexture,
    /// The renderer's context is released.
    Released,
    /// A buffer of the scene would pass the device's buffer size limits.
    OverDeviceLimits,
}

/// Whether every buffer of a scene fits the device: `buffer_sizes` are the vertex, block, index
/// and storage buffers in bytes, `storage_size` the storage one (also bound as a storage binding).
pub fn buffers_fit_device(buffer_sizes: &[u64], storage_size: u64, max_buffer: u64, max_storage_binding: u64) -> bool {
    buffer_sizes.iter().all(|&b| b <= max_buffer) && storage_size <= max_storage_binding
}

/// `CameraOverride` in shader.wgsl: delta view, projection, (on, sharp mip, relight, 0), light
/// scale.
pub(super) const CAMERA_OVERRIDE_SIZE: u64 = 160;

const IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// One GPU draw of the retained scene (`Op::Draw` with its range rebased onto the scene's lists).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RetainedDraw {
    pipeline: PipelineKey,
    textures: [Option<u64>; 2],
    samplers: [SamplerKey; 2],
    scissor: [u32; 4],
    class: DrawClass,
    first_index: u32,
    index_count: u32,
    /// The scene vertex its 16-bit indices count from.
    base_vertex: u32,
}

impl RetainedDraw {
    /// Whether the shadow pass draws it (`encode_batch`'s casters).
    fn casts(&self) -> bool {
        let p = &self.pipeline;
        p.modded && p.topology == 2 && p.depth_test && p.depth_write && self.class.casts_shadow()
    }

    /// Folds `next` into `self` when they are one `draw_indexed` (same rule as `merge_into`).
    fn merge(&mut self, next: &Self) -> bool {
        let same = self.pipeline == next.pipeline
            && self.textures == next.textures
            && self.samplers == next.samplers
            && self.scissor == next.scissor
            && self.class == next.class
            && self.base_vertex == next.base_vertex;
        if !same || self.first_index + self.index_count != next.first_index {
            return false;
        }
        self.index_count += next.index_count;
        true
    }
}

/// The `vp` of a [`Chunk`] that is always drawn: its vertices' final positions are not known on
/// the CPU (a state block whose modelview is not affine).
const NO_BOUNDS: u32 = u32::MAX;

/// The most indices a bounded [`Chunk`] spans.
const CHUNK_MAX_INDICES: u32 = 3072;

/// The longest side, in capture eye space units (metres in a city), a bounded [`Chunk`] grows to
/// by taking one more primitive: small enough that a close zoom, which sees a small part of a
/// scene captured whole, skips most of it. A single larger primitive is a chunk of its own.
const CHUNK_MAX_EXTENT: f32 = 48.0;

/// How far past the edge of the target, as a fraction of its half size, a chunk's box must lie
/// before a replay skips it: room for float rounding and for points and lines drawn a pixel wide.
const CULL_MARGIN: f32 = 0.05;

/// How far past the near or far plane, relative to `|w| + |z|` of its clip position, a box must lie before a
/// replay skips it for its depth: about 32 float steps, well past the rounding a GPU makes in a vertex's clip
/// depth, so a chunk the GPU might still draw at the very edge of the depth range is never skipped. A
/// perspective camera has little depth resolution near its far plane: with a near plane 1 m and a far plane
/// 16 km away, a chunk is skipped once it lies about 1 km past the far plane.
const DEPTH_ROUNDING: f64 = 1.0 / 262_144.0;

/// How far, in capture eye space units (metres in a city), the shadow pass may move a caster's vertices from
/// where the scene keeps them: the caster stage slides a building's or prop's hull back along the camera's view
/// by the margin its picture leaves around it (a few metres at the lowest pitch). A caster's box grows by it
/// before it is tested against the light's view. Plants are never tested: their shadow cards are shaped around
/// the plant's foot and crown.
const CASTER_SLACK: f32 = 32.0;

/// The side, in world metres, of the square ground tiles a retained scene groups its chunks by ([`SceneTile`]).
pub const SCENE_TILE_SIZE: f32 = 256.0;

/// A square of the ground plane, [`SCENE_TILE_SIZE`] metres on a side: tile (`x`, `z`) covers world x from
/// `x * 256` up to `(x + 1) * 256`, and likewise along z. A retained scene groups its chunks by the tile their
/// centre stands over; a replay tests a tile's box before its chunks, and a host asks which tiles a scene covers
/// ([`Renderer::static_scene_tiles`]) or whether it stands over a ground rectangle
/// ([`Renderer::static_scene_slot_overlaps`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SceneTile {
    pub x: i32,
    pub z: i32,
}

impl SceneTile {
    /// The tile holding the ground point (`world_x`, `world_z`).
    pub fn of(world_x: f32, world_z: f32) -> Self {
        let cell = |v: f32| (v / SCENE_TILE_SIZE).floor().trunc_sat::<i32>();
        Self { x: cell(world_x), z: cell(world_z) }
    }
}

/// A run of consecutive primitives of one [`RetainedDraw`] with the box around their vertices in
/// capture eye space: what a replay tests against the new camera, and skips when the whole box is
/// off the target.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Chunk {
    /// Its draw in the scene's list.
    draw: u32,
    first_index: u32,
    index_count: u32,
    /// Which of the scene's viewport remaps its vertices take, or [`NO_BOUNDS`].
    vp: u32,
    /// Whether a vertex of it has a depth offset ([`keep_depth_offset`]): its clip depth is not the replay
    /// camera's, so it is never skipped for its depth.
    offset: bool,
    min: [f32; 3],
    max: [f32; 3],
}

impl Chunk {
    /// Takes one more primitive (`count` indices of draw `draw`, right after its own) when the
    /// two can be tested as one: both unbounded, or both under the same viewport remap with the
    /// joint box and index count within the chunk limits.
    fn join(&mut self, draw: u32, vp: u32, offset: bool, min: [f32; 3], max: [f32; 3], count: u32) -> bool {
        if self.draw != draw || self.vp != vp {
            return false;
        }
        if vp != NO_BOUNDS {
            let lo: [f32; 3] = std::array::from_fn(|i| self.min[i].min(min[i]));
            let hi: [f32; 3] = std::array::from_fn(|i| self.max[i].max(max[i]));
            if self.index_count + count > CHUNK_MAX_INDICES || (0..3).any(|i| hi[i] - lo[i] > CHUNK_MAX_EXTENT) {
                return false;
            }
            (self.min, self.max) = (lo, hi);
            self.offset |= offset;
        }
        self.index_count += count;
        true
    }

    /// Its box grown by `slack` on every side.
    fn grown(&self, slack: f32) -> ([f32; 3], [f32; 3]) {
        (self.min.map(|v| v - slack), self.max.map(|v| v + slack))
    }
}

/// Where a box lies against a camera's view (or the light's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Overlap {
    /// Wholly off it: nothing of the box can be drawn.
    Outside,
    /// Cut by an edge, or not known.
    Partial,
    /// Wholly on it: every part of the box passes the test.
    Inside,
}

impl Overlap {
    /// Both tests at once: outside either, inside only when inside both.
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Outside, _) | (_, Self::Outside) => Self::Outside,
            (Self::Inside, Self::Inside) => Self::Inside,
            _ => Self::Partial,
        }
    }
}

/// Where the box `min`..`max` lies against `planes` (each a linear function of the position, negative outside):
/// outside when the whole box is beyond one plane, inside when the whole box is within every plane. A NaN (a
/// degenerate camera) compares false both ways: the box is partial, so a chunk is drawn.
// The bound is the 3 spatial axes of a 4-element plane, not its length.
fn plane_overlap(planes: &[[f32; 4]], min: &[f32; 3], max: &[f32; 3]) -> Overlap {
    let mut inside = true;
    for p in planes {
        let (mut most, mut least) = (p[3], p[3]);
        for (i, &pi) in p.iter().take(3).enumerate() {
            let (far, near) = if pi >= 0.0 { (max[i], min[i]) } else { (min[i], max[i]) };
            most += pi * far;
            least += pi * near;
        }
        if most < 0.0 {
            return Overlap::Outside;
        }
        inside &= least >= 0.0;
    }
    if inside { Overlap::Inside } else { Overlap::Partial }
}

/// The 8 corners of the box `min`..`max`, in f64.
fn corners(min: &[f32; 3], max: &[f32; 3]) -> impl Iterator<Item = [f64; 3]> {
    (0..8u8).map(move |c| std::array::from_fn(|i| f64::from(if c >> i & 1 == 0 { min[i] } else { max[i] })))
}

/// The near and far planes of a replay camera: its GL clip w and z rows as functions of a capture eye space
/// position (inside the depth range when `-w <= z <= w`).
#[derive(Clone, Copy, Debug)]
struct DepthCull {
    w: [f64; 4],
    z: [f64; 4],
}

impl DepthCull {
    /// The rows of `clip` (projection times delta view); None when one is not finite (a degenerate camera,
    /// never culled for depth).
    fn of(clip: &Mat4) -> Option<Self> {
        let row = |r: usize| -> [f64; 4] { std::array::from_fn(|c| f64::from(clip[c][r])) };
        let (w, z) = (row(3), row(2));
        w.iter().chain(&z).all(|v| v.is_finite()).then_some(Self { w, z })
    }

    /// Outside when every corner lies before the near plane (widened like the side planes, by [`CULL_MARGIN`])
    /// or every corner past the far plane, each by more than the GPU's rounding ([`DEPTH_ROUNDING`]): each of
    /// those regions is convex, so the whole box lies in it and the GPU clips all of it. Inside when every corner
    /// lies within both planes.
    fn overlap(&self, min: &[f32; 3], max: &[f32; 3]) -> Overlap {
        let (mut before_near, mut past_far, mut inside) = (true, true, true);
        for p in corners(min, max) {
            let at = |row: &[f64; 4]| row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3];
            let (w, z) = (at(&self.w), at(&self.z));
            let rounding = DEPTH_ROUNDING * (w.abs() + z.abs());
            // A NaN compares false everywhere: the box is partial.
            before_near &= w * (1.0 + f64::from(CULL_MARGIN)) + z < -rounding;
            past_far &= w - z < -rounding;
            inside &= w + z >= 0.0 && w - z >= 0.0;
        }
        if before_near || past_far {
            Overlap::Outside
        } else if inside {
            Overlap::Inside
        } else {
            Overlap::Partial
        }
    }
}

/// The replay eye in capture eye space and the farthest from it a drawn chunk may lie
/// ([`Renderer::set_static_scene_max_distance`]).
#[derive(Clone, Copy, Debug)]
struct Reach {
    eye: [f64; 3],
    max: f64,
}

impl Reach {
    /// Outside when the box's nearest point lies farther than the limit, inside when its farthest corner does
    /// not.
    fn overlap(&self, min: &[f32; 3], max: &[f32; 3]) -> Overlap {
        if min.iter().chain(max).any(|v| !v.is_finite()) {
            return Overlap::Partial;
        }
        let (mut nearest, mut farthest) = (0.0f64, 0.0f64);
        for i in 0..3 {
            let (lo, hi) = (f64::from(min[i]) - self.eye[i], f64::from(max[i]) - self.eye[i]);
            let gap = if lo > 0.0 {
                lo
            } else if hi < 0.0 {
                -hi
            } else {
                0.0
            };
            nearest += gap * gap;
            let reach = if lo.abs() > hi.abs() { lo.abs() } else { hi.abs() };
            farthest += reach * reach;
        }
        let limit = self.max * self.max;
        if nearest > limit {
            Overlap::Outside
        } else if farthest <= limit {
            Overlap::Inside
        } else {
            Overlap::Partial
        }
    }
}

/// What a replay camera sees, as tests of a capture eye space box: the target's side edges under each of the
/// scene's viewport remaps, the near and far planes, and how far from the eye a chunk may lie.
struct ViewCull {
    sides: Vec<[[f32; 4]; 4]>,
    depth: Option<DepthCull>,
    reach: Option<Reach>,
}

impl ViewCull {
    /// The tests of a replay through `proj` and `delta` of a scene with viewport remaps `vps`; `max_distance`
    /// applies only to a perspective `proj` whose eye the delta view places.
    fn new(vps: &[[f32; 4]], delta: &Mat4, proj: &Mat4, max_distance: Option<f32>) -> Self {
        let clip = mul(proj, delta);
        let perspective = proj[0][3] != 0.0 || proj[1][3] != 0.0 || proj[2][3] != 0.0;
        let reach = max_distance.filter(|_| perspective).and_then(|max| {
            // The replay eye is where the inverse delta view takes the origin.
            let inv = invert(delta)?;
            let w = f64::from(inv[3][3]);
            let eye: [f64; 3] = std::array::from_fn(|i| f64::from(inv[3][i]) / w);
            eye.iter().all(|v| v.is_finite()).then_some(Reach { eye, max: f64::from(max) })
        });
        Self { sides: vps.iter().map(|&vp| cull_planes(&clip, vp)).collect(), depth: DepthCull::of(&clip), reach }
    }

    /// Where a box of vertices under viewport remap `vp` lies; one with a depth `offset` is never ruled out
    /// for its depth.
    fn overlap(&self, vp: u32, offset: bool, min: &[f32; 3], max: &[f32; 3]) -> Overlap {
        let mut o = plane_overlap(&self.sides[vp as usize], min, max);
        if let Some(d) = self.depth.as_ref().filter(|_| !offset && o != Overlap::Outside) {
            o = o.and(d.overlap(min, max));
        }
        if let Some(r) = self.reach.as_ref().filter(|_| o != Overlap::Outside) {
            o = o.and(r.overlap(min, max));
        }
        o
    }
}

/// The six edges of the light's view (wgpu clip space: `-w <= x, y <= w`, `0 <= z <= w`) as functions of a
/// capture eye space position, each widened by [`CULL_MARGIN`]; `light` takes a capture eye space position to
/// the light's clip space.
fn light_planes(light: &Mat4) -> [[f32; 4]; 6] {
    let row = |r: usize| -> [f32; 4] { std::array::from_fn(|c| light[c][r]) };
    let (x, y, z, w) = (row(0), row(1), row(2), row(3));
    let wide = w.map(|v| v * (1.0 + CULL_MARGIN));
    let margin = w.map(|v| v * CULL_MARGIN);
    [
        std::array::from_fn(|i| wide[i] + x[i]),
        std::array::from_fn(|i| wide[i] - x[i]),
        std::array::from_fn(|i| wide[i] + y[i]),
        std::array::from_fn(|i| wide[i] - y[i]),
        std::array::from_fn(|i| margin[i] + z[i]),
        std::array::from_fn(|i| wide[i] - z[i]),
    ]
}

/// `p` taken through `m` (column-major), divided by its w.
fn transform_point(m: &Mat4, p: [f64; 3]) -> [f64; 3] {
    let e = |r: usize| (0..3).map(|c| f64::from(m[c][r]) * p[c]).sum::<f64>() + f64::from(m[3][r]);
    let w = e(3);
    std::array::from_fn(|r| e(r) / w)
}

/// The ground rectangle (min x, min z, max x, max z; world space) under the capture eye space box `min`..`max`;
/// `view_inv` takes capture eye space to world space.
fn ground_rect(view_inv: &Mat4, min: &[f32; 3], max: &[f32; 3]) -> [f32; 4] {
    let mut g = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for c in corners(min, max) {
        let w = transform_point(view_inv, c);
        let (x, z) = (w[0].to_f32_lossy(), w[2].to_f32_lossy());
        g = [g[0].min(x), g[1].min(z), g[2].max(x), g[3].max(z)];
    }
    g
}

/// Whether the ground rectangles `a` and `b` (min x, min z, max x, max z) share a point.
fn rects_meet(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// One tile of a scene's spatial index: the chunks standing over one [`SceneTile`] that share a viewport remap
/// and a depth-offset flag (so one test of the tile stands for a test of each), with the box around them.
#[derive(Clone, Debug)]
struct Tile {
    at: SceneTile,
    vp: u32,
    offset: bool,
    /// The box around its chunks (each grown by the index's slack), capture eye space.
    min: [f32; 3],
    max: [f32; 3],
    /// The ground rectangle under that box in world space: (min x, min z, max x, max z).
    ground: [f32; 4],
    /// Its chunks: `TileIndex::members[start..end]`, ascending.
    start: u32,
    end: u32,
}

/// What a scene's spatial index makes of a chunk ([`TileIndex::build`]).
enum TileRole {
    /// Not in this index.
    Skip,
    /// Never tested: always drawn.
    Always,
    /// Tested with its tile, under viewport remap `vp` and with or without a depth offset.
    Tiled { vp: u32, offset: bool },
}

/// A two-level spatial index of a scene's chunks: 256 m ground tiles, each with the box around its chunks, built
/// once per capture. A replay tests the tiles first: a tile wholly off the view rules out all its chunks at once,
/// one wholly on it keeps all of them untested, and only the chunks of a tile cut by an edge are tested one by
/// one. The chunks keep their scene order (the order they are drawn in); a tile only lists them.
#[derive(Debug, Default)]
struct TileIndex {
    tiles: Vec<Tile>,
    members: Vec<u32>,
    /// The chunks never tested (their vertices are not placed on the CPU), ascending.
    always: Vec<u32>,
    /// How much every chunk box grows before it is tested.
    slack: f32,
}

impl TileIndex {
    /// The index of the `chunks` (capture eye space boxes; `view_inv` takes capture eye space to world space)
    /// that `role` keeps, their boxes grown by `slack`.
    fn build(chunks: &[Chunk], view_inv: &Mat4, slack: f32, mut role: impl FnMut(&Chunk) -> TileRole) -> Self {
        let mut at: std::collections::HashMap<(SceneTile, u32, bool), usize> = std::collections::HashMap::new();
        let mut tiles: Vec<Tile> = Vec::new();
        let mut lists: Vec<Vec<u32>> = Vec::new();
        let mut always = Vec::new();
        for (i, k) in chunks.iter().enumerate() {
            let id = i.trunc::<u32>();
            let (vp, offset) = match role(k) {
                TileRole::Skip => continue,
                TileRole::Always => {
                    always.push(id);
                    continue;
                }
                TileRole::Tiled { vp, offset } => (vp, offset),
            };
            let (min, max) = k.grown(slack);
            let centre: [f64; 3] = std::array::from_fn(|a| 0.5 * (f64::from(k.min[a]) + f64::from(k.max[a])));
            let world = transform_point(view_inv, centre);
            let tile = SceneTile::of(world[0].to_f32_lossy(), world[2].to_f32_lossy());
            let t = *at.entry((tile, vp, offset)).or_insert_with(|| {
                tiles.push(Tile { at: tile, vp, offset, min, max, ground: [0.0; 4], start: 0, end: 0 });
                lists.push(Vec::new());
                tiles.len() - 1
            });
            let tile = &mut tiles[t];
            for a in 0..3 {
                tile.min[a] = tile.min[a].min(min[a]);
                tile.max[a] = tile.max[a].max(max[a]);
            }
            lists[t].push(id);
        }
        let mut members = Vec::with_capacity(lists.iter().map(Vec::len).sum());
        for (tile, list) in tiles.iter_mut().zip(lists) {
            tile.start = members.len().trunc::<u32>();
            members.extend(list);
            tile.end = members.len().trunc::<u32>();
            tile.ground = ground_rect(view_inv, &tile.min, &tile.max);
        }
        Self { tiles, members, always, slack }
    }

    /// How many chunks it holds.
    fn len(&self) -> u64 {
        (self.members.len() + self.always.len()) as u64
    }

    /// Marks in `vis` (one bit per chunk of a scene of `chunks` chunks, cleared first) every chunk of the index,
    /// untested.
    fn mark_all(&self, chunks: usize, vis: &mut Vec<u64>) {
        vis.clear();
        vis.resize(chunks.div_ceil(64), 0);
        for &i in self.members.iter().chain(&self.always) {
            vis[(i / 64) as usize] |= 1u64 << (i % 64);
        }
    }

    /// Marks in `vis` (one bit per chunk of `chunks`, cleared first) the chunks of the index that `test` does not
    /// rule out (`test` answers where a box under a viewport remap, with or without a depth offset, lies).
    /// Answers how many tiles were tested, wholly outside and wholly inside.
    fn mark(
        &self,
        chunks: &[Chunk],
        vis: &mut Vec<u64>,
        test: impl Fn(u32, bool, &[f32; 3], &[f32; 3]) -> Overlap,
    ) -> (u64, u64, u64) {
        vis.clear();
        vis.resize(chunks.len().div_ceil(64), 0);
        let set = |vis: &mut Vec<u64>, i: u32| vis[(i / 64) as usize] |= 1u64 << (i % 64);
        for &i in &self.always {
            set(vis, i);
        }
        let (mut outside, mut inside) = (0u64, 0u64);
        for t in &self.tiles {
            let members = &self.members[t.start as usize..t.end as usize];
            match test(t.vp, t.offset, &t.min, &t.max) {
                Overlap::Outside => outside += 1,
                Overlap::Inside => {
                    inside += 1;
                    for &i in members {
                        set(vis, i);
                    }
                }
                Overlap::Partial => {
                    for &i in members {
                        let k = &chunks[i as usize];
                        let (min, max) = k.grown(self.slack);
                        if test(k.vp, k.offset, &min, &max) != Overlap::Outside {
                            set(vis, i);
                        }
                    }
                }
            }
        }
        (self.tiles.len() as u64, outside, inside)
    }
}

/// A run of one draw's indices a replay submits as one `draw_indexed`: (draw, first index, index count).
type Run = (u32, u32, u32);

/// The chunks marked in `vis`, in scene order, appended to `out` as GPU draws: consecutive chunks of one draw
/// whose indices follow on go out as one `draw_indexed`, so with nothing skipped the scene is drawn exactly as it
/// was captured. Answers how many chunks were marked.
fn marked_runs(chunks: &[Chunk], vis: &[u64], out: &mut Vec<Run>) -> u64 {
    let mut marked = 0u64;
    let mut run: Option<Run> = None;
    for (word, &bits) in vis.iter().enumerate() {
        let mut bits = bits;
        while bits != 0 {
            let k = &chunks[word * 64 + bits.trailing_zeros() as usize];
            bits &= bits - 1;
            marked += 1;
            if let Some(r) = &mut run
                && r.0 == k.draw
                && r.1 + r.2 == k.first_index
            {
                r.2 += k.index_count;
                continue;
            }
            out.extend(run.replace((k.draw, k.first_index, k.index_count)));
        }
    }
    out.extend(run);
    marked
}

/// What a scene's casters were drawn into the shadow map under: while the map's generation (no clear since),
/// the light matrix, the frame's inverse view (where the caster stage places world space and the view direction
/// it slides hulls along) and the replay camera are the same, the map still holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShadowKey {
    map: u64,
    light_vp: [u32; 16],
    inv_view: [u32; 16],
    view: [u32; 16],
}

impl ShadowKey {
    fn new(map: u64, light_vp: &Mat4, inv_view: &Mat4, view: &Mat4) -> Self {
        Self { map, light_vp: mat_bits(light_vp), inv_view: mat_bits(inv_view), view: mat_bits(view) }
    }
}

/// The bits of `m`'s elements, column by column: equal bits, equal results from every computation on it.
fn mat_bits(m: &Mat4) -> [u32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4].to_bits())
}

/// What a scene's culled main pass draws depend on besides the scene itself: the delta view and projection (bit
/// for bit), the distance limit and whether culling is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CullKey {
    delta: [u32; 16],
    proj: [u32; 16],
    max_distance: Option<u32>,
    cull: bool,
}

impl CullKey {
    fn new(delta: &Mat4, proj: &Mat4, max_distance: Option<f32>, cull: bool) -> Self {
        Self { delta: mat_bits(delta), proj: mat_bits(proj), max_distance: max_distance.map(f32::to_bits), cull }
    }
}

/// The most scissor boxes a scene's draws may change through and still be recorded into draw bundles (one bundle
/// per run of draws under one box); past it the scene is encoded draw by draw.
const MAX_SCENE_BUNDLES: usize = 64;

/// A scene's draws recorded for replay: one bundle per run of draws under one scissor box, in draw order.
struct SceneBundles {
    /// The binding generation the bundles' pipelines and texture groups were taken under ([`Retained::bindings_gen`]).
    bindings_gen: u64,
    /// The frame group the modded pipelines' draws bind, when one of them is recorded.
    frame: Option<wgpu::BindGroup>,
    /// Each run's scissor box (x, y, width, height) and its bundle.
    runs: Vec<([u32; 4], wgpu::RenderBundle)>,
    /// The texture group binds recorded (the frame stats count them per replay as the direct path does).
    tex_binds: u64,
}

/// What a scene's last replay worked out, reused by the next one while what it depends on is the same. Only live
/// replays use it: deterministic runs and readback scopes never replay.
#[derive(Default)]
// Array length from a const: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_truncation)]
struct ReplayCache {
    /// The binding generation under which the pipelines, samplers and texture groups its draws use were last made.
    bindings_gen: Option<u64>,
    /// The replay camera block the GPU holds.
    camera: Option<[u8; CAMERA_OVERRIDE_SIZE as usize]>,
    /// What the main pass's draws in `runs` were culled under (None: no replay yet).
    cull: Option<CullKey>,
    /// The main pass's draws of the last replay.
    runs: Vec<Run>,
    /// What the culling of `runs` reported: its tile, culled and draw counts.
    cull_stats: StaticReplayStats,
    /// Whether `runs` are also the draws of the replay before the last one: only draws that repeat are recorded.
    runs_repeated: bool,
    /// `runs` recorded into draw bundles.
    bundles: Option<SceneBundles>,
}

/// The left, right, bottom and top edges of the target as functions of a capture eye space
/// position (negative past the edge, widened by [`CULL_MARGIN`]), for vertices taken through
/// `clip` (projection times delta view) and then the viewport remap `vp`.
fn cull_planes(clip: &Mat4, vp: [f32; 4]) -> [[f32; 4]; 4] {
    let row = |r: usize| -> [f32; 4] { std::array::from_fn(|c| clip[c][r]) };
    let (x, y, w) = (row(0), row(1), row(3));
    let x: [f32; 4] = std::array::from_fn(|i| x[i] * vp[0] + w[i] * vp[2]);
    let y: [f32; 4] = std::array::from_fn(|i| y[i] * vp[1] + w[i] * vp[3]);
    let w = w.map(|v| v * (1.0 + CULL_MARGIN));
    [
        std::array::from_fn(|i| w[i] + x[i]),
        std::array::from_fn(|i| w[i] - x[i]),
        std::array::from_fn(|i| w[i] + y[i]),
        std::array::from_fn(|i| w[i] - y[i]),
    ]
}

/// The viewport remap and box (capture eye space) of one primitive (scene vertices `ids`), when
/// every vertex is bounded under the same remap and finite; None otherwise. A vertex of a block
/// that kept its modelview (`block_model`) is taken through it first.
fn prim_bounds(
    ids: &[u32],
    verts: &[CanonicalVertex],
    vert_blocks: &[u32],
    block_vp: &[u32],
    block_model: &[Option<[f64; 16]>],
    block_offset: &[bool],
) -> Option<(u32, bool, [f32; 3], [f32; 3])> {
    let vp = block_vp[vert_blocks[*ids.first()? as usize] as usize];
    if vp == NO_BOUNDS {
        return None;
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    let mut offset = false;
    for &id in ids {
        let block = vert_blocks[id as usize] as usize;
        if block_vp[block] != vp {
            return None;
        }
        offset |= block_offset[block];
        let mut v = verts[id as usize];
        if let Some(m) = &block_model[block] {
            transform_position(m, &mut v);
        }
        for i in 0..3 {
            let p = f32::from_bits(v.0[i]);
            if !p.is_finite() {
                return None;
            }
            lo[i] = lo[i].min(p);
            hi[i] = hi[i].max(p);
        }
    }
    Some((vp, offset, lo, hi))
}

/// What the last replay drew and skipped ([`Renderer::static_scene_replay_stats`]); a batched replay
/// ([`Renderer::replay_static_scene_slots`]) adds up its slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StaticReplayStats {
    /// The scene's chunks (runs of primitives tested as one).
    pub chunks: u64,
    /// Chunks that are always drawn: their final positions are not known on the CPU.
    pub unbounded: u64,
    /// Chunks skipped: wholly off the target from the replay camera (past its sides, before its near
    /// plane, past its far plane or farther than the maximum distance).
    pub culled: u64,
    /// GPU draws submitted for the chunks that were not skipped.
    pub gpu_draws: u64,
    /// Ground tiles tested before their chunks ([`SceneTile`]).
    pub tiles: u64,
    /// Tiles wholly off the target: none of their chunks was tested.
    pub tiles_culled: u64,
    /// Tiles wholly on the target: all their chunks were drawn untested.
    pub tiles_inside: u64,
    /// Scenes drawn.
    pub slots: u64,
    /// Scenes whose shadow casters the shadow map already held: drawn without them.
    pub shadow_skipped: u64,
    /// Shadow-casting chunks skipped: wholly outside the light's view.
    pub casters_culled: u64,
    /// Scenes drawn with the culled draws of their last replay, untested: the same camera, projection, distance
    /// limit and culling switch.
    pub cull_reused: u64,
    /// Scenes whose replay camera block was written; one the GPU already holds is not written again.
    pub camera_writes: u64,
    /// Scenes drawn from their recorded draw bundles instead of encoding every draw (live replays whose draws
    /// repeat those of the replay before).
    pub bundled: u64,
    /// Scenes whose draw bundles this replay recorded.
    pub bundle_records: u64,
}

impl StaticReplayStats {
    /// Adds `o`'s counts to these.
    fn add(&mut self, o: &Self) {
        self.chunks += o.chunks;
        self.unbounded += o.unbounded;
        self.culled += o.culled;
        self.gpu_draws += o.gpu_draws;
        self.tiles += o.tiles;
        self.tiles_culled += o.tiles_culled;
        self.tiles_inside += o.tiles_inside;
        self.slots += o.slots;
        self.shadow_skipped += o.shadow_skipped;
        self.casters_culled += o.casters_culled;
        self.cull_reused += o.cull_reused;
        self.camera_writes += o.camera_writes;
        self.bundled += o.bundled;
        self.bundle_records += o.bundle_records;
    }
}

/// One scene of a batched replay ([`Renderer::replay_static_scene_slots`]): slot `slot` drawn from `view` /
/// `proj` (GL eye and clip space, column-major).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticSlotReplay {
    pub slot: u64,
    pub view: Mat4,
    pub proj: Mat4,
}

/// A capture in progress: the batches submitted since `begin_static_scene_capture`, concatenated
/// (vertex, block and index numbers rebased onto the whole scene).
struct Capture {
    view: Mat4,
    /// Back buffer size and render scale at the start: the scissor boxes are in target pixels.
    target: (u32, u32, u32),
    verts: Vec<CanonicalVertex>,
    vert_blocks: Vec<u32>,
    /// Each draw's indices, relative to its base vertex.
    indices: Vec<u16>,
    uniforms: Vec<u32>,
    /// The scene's distinct state blocks and where each is in `uniforms`.
    block_ids: std::collections::HashMap<[u32; BLOCK_WORDS], u32>,
    /// Frame log only: the state blocks the batches handed over, before sharing.
    batch_blocks: u64,
    /// Frame log only: primitives that took their own vertex copies (too far apart for 16 bits).
    far_prims: u64,
    /// Scratch: a batch vertex's number in the scene (`u32::MAX`: no index named it yet).
    remap: Vec<u32>,
    /// Whether a vertex so far has a non-zero second texture coordinate: without one the scene
    /// keeps 24-byte vertices (no uv1; replay reads it as zero).
    uv1_used: bool,
    draws: Vec<RetainedDraw>,
    /// The draws cut into runs a replay tests against its camera.
    chunks: Vec<Chunk>,
    /// Per scene state block: which of `vps` its vertices take, or [`NO_BOUNDS`] when the CPU
    /// cannot place them (a modelview that is not affine).
    block_vp: Vec<u32>,
    /// Per scene state block that kept an affine modelview (a texture unit reads the raw vertex
    /// position): that modelview (column-major), which takes its vertices to capture eye space
    /// for their bounds. None for a baked block (its vertices are already there) and for one the
    /// CPU cannot place.
    block_model: Vec<Option<[f64; 16]>>,
    /// Per scene state block: whether it adds a depth offset to the replay camera's projection
    /// ([`keep_depth_offset`]).
    block_offset: Vec<bool>,
    /// The distinct viewport remaps of the bounded state blocks.
    vps: Vec<[f32; 4]>,
    bytes: u64,
    /// The global light the host reported when the capture began ([`Renderer::set_static_scene_light`]).
    light: Option<[f32; 3]>,
    /// The camera projection the host reported when the capture began
    /// ([`Renderer::set_static_scene_projection`]).
    proj: Option<Mat4>,
    /// How the capture is taken.
    opts: StaticCaptureOptions,
    /// Why the scene cannot be retained (over the cap, a clear between its draws, a readback
    /// scope); None while it still can.
    failed: Option<CaptureFailReason>,
}

impl Capture {
    fn fail(&mut self, reason: CaptureFailReason) {
        if self.failed.is_none() {
            self.failed = Some(reason);
        }
        self.verts = Vec::new();
        self.vert_blocks = Vec::new();
        self.indices = Vec::new();
        self.uniforms = Vec::new();
        self.block_ids = std::collections::HashMap::new();
        self.remap = Vec::new();
        self.draws = Vec::new();
        self.chunks = Vec::new();
    }
}

/// A retained scene in VRAM.
struct Scene {
    view: Mat4,
    view_inv: Mat4,
    target: (u32, u32, u32),
    vb: wgpu::Buffer,
    db: wgpu::Buffer,
    ib: wgpu::Buffer,
    /// With compact vertices (`vb` holds 24 bytes each): the one zero uv1 the draws read.
    zero_uv1: Option<wgpu::Buffer>,
    /// The state blocks (binding 0) and the replay camera (binding 1): the scene's group 0.
    _ub: wgpu::Buffer,
    camera: wgpu::Buffer,
    group: wgpu::BindGroup,
    draws: Vec<RetainedDraw>,
    /// The draws cut into runs with their boxes, in draw order, and the viewport remaps they name.
    chunks: Vec<Chunk>,
    vps: Vec<[f32; 4]>,
    /// The chunks by ground tile, for the replay camera's test.
    tiles: TileIndex,
    /// The shadow-casting chunks by ground tile, for the light's test.
    caster_tiles: TileIndex,
    /// What its casters were last drawn into the shadow map under; the map still holds them while
    /// the key is the same.
    shadow_key: Option<ShadowKey>,
    /// What the draws use, distinct: checked or made once per replay instead of per draw (the
    /// textures sorted, and shared with the published residency).
    textures: Arc<[u64]>,
    pipelines: Vec<PipelineKey>,
    samplers: Vec<SamplerKey>,
    tex_keys: Vec<([Option<u64>; 2], [SamplerKey; 2])>,
    bytes: u64,
    /// The global light its draws were lit with (None: unknown, never relit).
    light: Option<[f32; 3]>,
    /// What its last replay worked out.
    replay: ReplayCache,
}

impl Scene {
    /// Whether it may draw over the ground rectangle `ground` (min x, min z, max x, max z; world space): the box
    /// of one of its chunks reaches over it, or it has a chunk the CPU cannot place.
    fn overlaps(&self, ground: [f32; 4]) -> bool {
        let t = &self.tiles;
        !t.always.is_empty()
            || t.tiles.iter().filter(|tile| rects_meet(tile.ground, ground)).any(|tile| {
                t.members[tile.start as usize..tile.end as usize].iter().any(|&i| {
                    let k = &self.chunks[i as usize];
                    rects_meet(ground_rect(&self.view_inv, &k.min, &k.max), ground)
                })
            })
    }
}

/// One resident scene and when it was last captured or replayed (the LRU order).
struct Slot {
    key: u64,
    scene: Scene,
    last_used: u64,
}

/// Which scenes are resident, the textures each samples and what they take together, as last
/// published by the renderer: lets a thread other than the renderer's ask without waiting for the
/// draws queued ahead of the question ([`Renderer::set_scene_residency`]).
#[derive(Debug, Default)]
pub struct SceneResidency {
    bytes: AtomicU64,
    /// Each resident slot with the textures its scene samples (sorted).
    slots: Mutex<Vec<(u64, Arc<[u64]>)>>,
    /// How many times the renderer published (diagnostics, tests).
    publishes: AtomicU64,
}

impl SceneResidency {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(u64, Arc<[u64]>)>> {
        self.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether slot `slot` holds a scene.
    pub fn contains(&self, slot: u64) -> bool {
        self.lock().iter().any(|(k, _)| *k == slot)
    }

    /// The VRAM every retained scene takes together.
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Acquire)
    }

    /// The caller dropped `slot` (the renderer is told in order and publishes again).
    pub fn forget(&self, slot: u64) {
        self.lock().retain(|(k, _)| *k != slot);
    }

    /// The caller dropped every scene.
    pub fn forget_all(&self) {
        self.lock().clear();
    }

    /// The resident slots whose scenes sample one of `uids`: the renderer drops them once it
    /// learns those textures are gone.
    pub fn slots_sampling(&self, uids: &[u64]) -> Vec<u64> {
        if uids.is_empty() {
            return Vec::new();
        }
        let slots = self.lock();
        slots.iter().filter(|(_, tex)| uids.iter().any(|u| tex.binary_search(u).is_ok())).map(|(k, _)| *k).collect()
    }

    /// Replaces what is published: `slots` are (key, sorted sampled textures).
    pub(in crate::wgpu_driver) fn set(&self, slots: impl IntoIterator<Item = (u64, Arc<[u64]>)>, bytes: u64) {
        let mut published = self.lock();
        published.clear();
        published.extend(slots);
        self.bytes.store(bytes, Ordering::Release);
        self.publishes.fetch_add(1, Ordering::Relaxed);
    }

    /// Exists only in Avenue (diagnostics, tests): how many times the renderer published.
    pub fn publish_count(&self) -> u64 {
        self.publishes.load(Ordering::Relaxed)
    }
}

/// Whether the sorted lists `a` and `b` share a value: each value of the shorter one is looked up in the longer one
/// when it is much shorter, the two are walked together otherwise.
fn sorted_share_any(a: &[u64], b: &[u64]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len().saturating_mul(16) < long.len() {
        return short.iter().any(|v| long.binary_search(v).is_ok());
    }
    let (mut i, mut j) = (0, 0);
    while let (Some(x), Some(y)) = (short.get(i), long.get(j)) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return true,
        }
    }
    false
}

/// The distinct values of `items`, each where it first appears.
fn first_seen<T: Copy + Eq + std::hash::Hash>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().filter(|&v| seen.insert(v)).collect()
}

/// The renderer's retained-scene state.
#[derive(Default)]
pub(super) struct Retained {
    capture: Option<Box<Capture>>,
    /// The slot the capture in progress goes into.
    capture_slot: u64,
    /// The resident scenes (at most [`MAX_RETAINED_SLOTS`]).
    slots: Vec<Slot>,
    /// The LRU clock: bumped by every capture and replay.
    clock: u64,
    /// Frame log only: replays and their CPU time since the last summary line.
    replay_hits: u32,
    replay_ns: u64,
    /// The game's current global light ([`Renderer::set_static_scene_light`]): kept by a capture,
    /// and the relight target of a replay.
    light: Option<[f32; 3]>,
    /// The camera projection of the next capture ([`Renderer::set_static_scene_projection`]).
    proj: Option<Mat4>,
    /// Whether replays draw every chunk ([`Renderer::set_static_scene_culling`]).
    cull_off: bool,
    /// Whether replays encode every draw instead of replaying recorded draw bundles
    /// ([`Renderer::set_static_scene_bundles`]).
    bundles_off: bool,
    /// Bumped whenever cached texture groups or pipelines are dropped: a scene's draws find what they use again,
    /// and record their draw bundles again, once the generation they were made under is gone.
    bindings_gen: u64,
    /// How far from a perspective replay's eye a chunk may lie ([`Renderer::set_static_scene_max_distance`]).
    max_distance: Option<f32>,
    /// Bumped whenever the shadow map may have lost what it held (a clear, a new light matrix): a scene's
    /// casters are in the map only while it has the generation they were drawn under.
    shadow_map_gen: u64,
    /// What the last replay drew and skipped.
    last_replay: StaticReplayStats,
    /// Where residency is published for another thread, when there is one.
    mirror: Option<Arc<SceneResidency>>,
    /// Replay scratch: which chunks are drawn, the main pass's draws of a scene tested again, and the GPU draws of
    /// the shadow pass.
    vis: Vec<u64>,
    runs: Vec<Run>,
    caster_runs: Vec<Run>,
}

impl Retained {
    /// Publishes the resident slots; `incoming` is a scene (key, bytes, sampled textures) accepted
    /// but still being uploaded.
    fn publish(&self, incoming: Option<(u64, u64, &Arc<[u64]>)>) {
        if let Some(m) = &self.mirror {
            let bytes = self.total_bytes() + incoming.map_or(0, |(_, b, _)| b);
            let slots = self.slots.iter().map(|s| (s.key, Arc::clone(&s.scene.textures)));
            m.set(slots.chain(incoming.map(|(k, _, t)| (k, Arc::clone(t)))), bytes);
        }
    }

    fn slot(&self, key: u64) -> Option<&Slot> {
        self.slots.iter().find(|s| s.key == key)
    }

    fn take_slot(&mut self, key: u64) -> Option<Slot> {
        let i = self.slots.iter().position(|s| s.key == key)?;
        Some(self.slots.swap_remove(i))
    }

    fn total_bytes(&self) -> u64 {
        self.slots.iter().map(|s| s.scene.bytes).sum()
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Evicts least recently used slots until `incoming` more bytes and one more slot fit.
    /// Region-tile scenes go first and never push out a city scene ([`pool_evictions`]).
    fn make_room(&mut self, key: u64, incoming: u64) {
        let resident: Vec<(u64, u64, u64)> = self.slots.iter().map(|s| (s.key, s.scene.bytes, s.last_used)).collect();
        for key in pool_evictions(&resident, key, incoming, total_budget(), MAX_RETAINED_SLOTS, MAX_REGION_TILE_SLOTS) {
            drop(self.take_slot(key));
        }
    }
}

/// The slots to evict, least recently used first, so that one more scene of `incoming` bytes fits
/// in `budget` bytes and `max_slots` slots; `resident` is (key, bytes, last used).
pub fn lru_evictions(resident: &[(u64, u64, u64)], incoming: u64, budget: u64, max_slots: usize) -> Vec<u64> {
    let mut by_age: Vec<_> = resident.to_vec();
    by_age.sort_by_key(|&(_, _, used)| used);
    let mut total: u64 = resident.iter().map(|&(_, b, _)| b).sum();
    let mut count = resident.len();
    let mut out = Vec::new();
    for (key, bytes, _) in by_age {
        if count < max_slots && total + incoming <= budget {
            break;
        }
        out.push(key);
        total -= bytes;
        count -= 1;
    }
    out
}

/// The slots to evict, oldest first within each pool, so that one more scene `incoming_key` of `incoming` bytes fits
/// in `budget` bytes, `max_city` city slots and `max_tiles` region-tile slots; `resident` is (key, bytes, last
/// used). A new region-tile scene evicts only region-tile scenes (all of them, if it must) and never a city scene.
/// A new city scene evicts region-tile scenes before any city scene, and city scenes only for the city slot cap and
/// the byte budget.
pub fn pool_evictions(
    resident: &[(u64, u64, u64)],
    incoming_key: u64,
    incoming: u64,
    budget: u64,
    max_city: usize,
    max_tiles: usize,
) -> Vec<u64> {
    use std::collections::VecDeque;
    let (mut tiles, mut city): (Vec<_>, Vec<_>) = resident.iter().copied().partition(|&(k, ..)| is_region_tile_slot(k));
    tiles.sort_by_key(|&(_, _, used)| used);
    city.sort_by_key(|&(_, _, used)| used);
    let (mut tiles, mut city) = (VecDeque::from(tiles), VecDeque::from(city));
    let mut total: u64 = resident.iter().map(|&(_, b, _)| b).sum();
    let mut out = Vec::new();
    fn evict(pool: &mut VecDeque<(u64, u64, u64)>, out: &mut Vec<u64>, total: &mut u64) {
        if let Some((key, bytes, _)) = pool.pop_front() {
            out.push(key);
            *total -= bytes;
        }
    }
    let incoming_is_tile = is_region_tile_slot(incoming_key);
    if incoming_is_tile {
        while !tiles.is_empty() && tiles.len() >= max_tiles {
            evict(&mut tiles, &mut out, &mut total);
        }
    } else {
        while !city.is_empty() && city.len() >= max_city {
            evict(&mut city, &mut out, &mut total);
        }
    }
    while total + incoming > budget {
        if !tiles.is_empty() {
            evict(&mut tiles, &mut out, &mut total);
        } else if !city.is_empty() && !incoming_is_tile {
            evict(&mut city, &mut out, &mut total);
        } else {
            break;
        }
    }
    out
}

/// Bytes of a vertex as the immediate path draws it ([`CanonicalVertex`]).
const VERTEX_BYTES: u64 = 32;
/// Bytes of a retained vertex without uv1: position, colour and uv0 (its first six words).
const COMPACT_VERTEX_BYTES: u64 = 24;

/// The largest 16-bit index a retained draw uses (the one above it is left alone: the strip
/// restart value).
const MAX_SHORT_INDEX: u32 = 0xFFFE;

/// Where a state block keeps its modelview, and each texture unit its coordinate source
/// (`Uniforms` in shader.wgsl), in words.
const BLOCK_MODELVIEW: usize = 16;
/// Where a state block keeps its draw class (`Uniforms.alpha.w`, a float), in words.
const BLOCK_CLASS: usize = 59;
const BLOCK_UNIT_SOURCE: [usize; 2] = [65, 109];
/// Where a state block keeps its viewport remap (`Uniforms.vp`), in words.
const BLOCK_VP: usize = 60;
/// The coordinate source of a unit that reads the vertex position.
const SOURCE_POSITION: u32 = 2;

/// Moves a state block's modelview out of the block: when the transform is affine, no texture
/// unit reads the raw vertex position and the draw is not a plant, the block's modelview becomes the
/// identity and the transform is answered (column-major), for the draw's vertices to take instead
/// ([`transform_position`]). None, with the block as it was, otherwise: a plant's shadow (a tree's
/// or ground cover's) is cast from the model's foot, which the shaders find through its modelview.
fn bake_modelview(block: &mut [u32; BLOCK_WORDS]) -> Option<[f64; 16]> {
    if BLOCK_UNIT_SOURCE.iter().any(|&w| block[w] == SOURCE_POSITION) {
        return None;
    }
    let class = f32::from_bits(block[BLOCK_CLASS]);
    if [DrawClass::Flora, DrawClass::GroundCover].iter().any(|c| class == c.id().to_f32_lossy()) {
        return None;
    }
    let m = affine_modelview(block)?;
    for (i, w) in block[BLOCK_MODELVIEW..BLOCK_MODELVIEW + 16].iter_mut().enumerate() {
        *w = (if i % 5 == 0 { 1.0f32 } else { 0.0 }).to_bits();
    }
    Some(m)
}

/// A state block's modelview (column-major) when it is affine and finite: a transform the CPU can
/// take a vertex through. None otherwise.
fn affine_modelview(block: &[u32; BLOCK_WORDS]) -> Option<[f64; 16]> {
    let m: [f32; 16] = std::array::from_fn(|i| f32::from_bits(block[BLOCK_MODELVIEW + i]));
    let affine = m[3] == 0.0 && m[7] == 0.0 && m[11] == 0.0 && m[15] == 1.0 && m.iter().all(|v| v.is_finite());
    affine.then(|| m.map(f64::from))
}

/// Turns a captured state block's projection into what a replay adds to its camera's projection
/// for that draw: the depth row of the draw's projection minus `camera`'s (the capture camera's
/// own projection), every other element zero. A draw the game loaded a depth offset for (terrain
/// shadows and decals lying on the ground) so stays that much nearer under any replay camera; a
/// draw with the camera's projection, or a capture without a known one, adds nothing.
fn keep_depth_offset(block: &mut [u32; BLOCK_WORDS], camera: Option<&Mat4>) {
    for (i, w) in block[..16].iter_mut().enumerate() {
        let delta = match camera {
            Some(p) if i % 4 == 2 => f32::from_bits(*w) - p[i / 4][2],
            _ => 0.0,
        };
        *w = delta.to_bits();
    }
}

/// `v`'s position taken through the affine transform `m` (column-major).
fn transform_position(m: &[f64; 16], v: &mut CanonicalVertex) {
    let p: [f64; 3] = std::array::from_fn(|i| f64::from(f32::from_bits(v.0[i])));
    for r in 0..3 {
        let e = m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
        v.0[r] = e.to_f32_lossy().to_bits();
    }
}

/// Whether `v` has a non-zero second texture coordinate (words 6 and 7).
fn uses_uv1(v: &CanonicalVertex) -> bool {
    v.0[6] != 0 || v.0[7] != 0
}

fn mb(bytes: u64) -> f64 {
    bytes.to_f64_lossy() / f64::from(1u32 << 20)
}

/// `a * b` of column-major matrices.
fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [[0.0f32; 4]; 4];
    for (c, col) in m.iter_mut().enumerate() {
        for (r, v) in col.iter_mut().enumerate() {
            let s: f64 = (0..4).map(|k| f64::from(a[k][r]) * f64::from(b[c][k])).sum();
            *v = s.to_f32_lossy();
        }
    }
    m
}

/// The inverse of `m` (computed in f64); None when it is singular or not finite.
pub(super) fn invert(m: &Mat4) -> Option<Mat4> {
    // Row-major copy: a[r][c].
    let a: [[f64; 4]; 4] = std::array::from_fn(|r| std::array::from_fn(|c| f64::from(m[c][r])));
    // Gauss-Jordan with partial pivoting on [a | I].
    let mut aug = [[0.0f64; 8]; 4];
    for r in 0..4 {
        aug[r][..4].copy_from_slice(&a[r]);
        aug[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&x, &y| aug[x][col].abs().total_cmp(&aug[y][col].abs()))?;
        if !aug[pivot][col].is_finite() || aug[pivot][col].abs() < 1e-30 {
            return None;
        }
        aug.swap(col, pivot);
        let p = aug[col][col];
        for v in &mut aug[col] {
            *v /= p;
        }
        for r in 0..4 {
            if r != col {
                let f = aug[r][col];
                if f != 0.0 {
                    let pivot_row = aug[col];
                    for (v, pv) in aug[r].iter_mut().zip(pivot_row) {
                        *v -= f * pv;
                    }
                }
            }
        }
    }
    let inv: Mat4 = std::array::from_fn(|c| std::array::from_fn(|r| aug[r][4 + c].to_f32_lossy()));
    inv.iter().flatten().all(|v| v.is_finite()).then_some(inv)
}

/// The camera override's bytes (`CameraOverride` in shader.wgsl): `active` turns the replay camera
/// on (`on.x`), `sharp_mip` the live-only mip bias (`on.y`, never in deterministic runs or a
/// readback scope), `light_scale` the replay's relight (`on.z` and `light_scale.rgb`; None: the
/// captured lighting as it is).
// Array length from a const: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_truncation)]
pub(super) fn camera_bytes(
    delta_view: &Mat4,
    proj: &Mat4,
    active: bool,
    sharp_mip: bool,
    light_scale: Option<[f32; 3]>,
) -> [u8; CAMERA_OVERRIDE_SIZE as usize] {
    let mut out = [0u8; CAMERA_OVERRIDE_SIZE as usize];
    let [sr, sg, sb] = light_scale.unwrap_or([1.0; 3]);
    let words = delta_view.iter().chain(proj).flatten().map(|v| v.to_bits()).chain([
        u32::from(active),
        u32::from(sharp_mip),
        u32::from(light_scale.is_some()),
        0,
        sr.to_bits(),
        sg.to_bits(),
        sb.to_bits(),
        1.0f32.to_bits(),
    ]);
    for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *chunk = w.to_le_bytes();
    }
    out
}

/// The relight of a scene captured under global light `captured` and replayed under `now`: per
/// channel `now / captured` (1 for a channel captured black: nothing to scale), or None when either
/// is unknown or they are equal (the replay then draws the captured pixels exactly).
pub fn relight_scale(captured: Option<[f32; 3]>, now: Option<[f32; 3]>) -> Option<[f32; 3]> {
    let (c, n) = (captured?, now?);
    if c == n {
        return None;
    }
    Some(std::array::from_fn(|i| if c[i] > 1.0e-6 { n[i] / c[i] } else { 1.0 }))
}

impl Renderer {
    /// Publishes the resident scenes into `mirror`, now and after every change.
    pub fn set_scene_residency(&mut self, mirror: Arc<SceneResidency>) {
        self.retained.mirror = Some(mirror);
        self.retained.publish(None);
    }

    /// The game's current global lighting colour, which every lit static draw multiplies (None:
    /// unknown or the static view unlit). A capture keeps it with its scene; a replay under another
    /// light scales each lit draw's light model ambient by `now / captured` ([`relight_scale`]), so
    /// a day/night step replays the resident scenes instead of capturing them again.
    pub fn set_static_scene_light(&mut self, light: Option<[f32; 3]>) {
        self.retained.light = light;
    }

    /// The camera's own projection (column-major) for the captures that follow. A captured draw
    /// whose projection differs from it in depth (the game's depth offset, which lifts terrain
    /// shadows and decals off the ground they lie on) keeps that difference when replayed under
    /// another camera projection. None: replays give every draw the replay camera's depth.
    pub fn set_static_scene_projection(&mut self, proj: Option<Mat4>) {
        self.retained.proj = proj;
    }

    /// Exists only in Avenue, for speed: draws what is queued, then starts keeping every draw that
    /// follows (still drawn as usual) as a static scene seen from `capture_view` (the view matrix
    /// of those draws' modelviews, column-major), for slot [`DEFAULT_SLOT`]. The slot's previous
    /// scene and any capture in progress are dropped.
    pub fn begin_static_scene_capture(&mut self, capture_view: Mat4) {
        self.begin_static_scene_capture_slot(DEFAULT_SLOT, capture_view);
    }

    /// [`Self::begin_static_scene_capture`] into slot `slot`; the other slots stay resident.
    pub fn begin_static_scene_capture_slot(&mut self, slot: u64, capture_view: Mat4) {
        self.begin_static_scene_capture_slot_with(slot, capture_view, StaticCaptureOptions::default());
    }

    /// [`Self::begin_static_scene_capture_slot`] taken as `opts` says (offscreen: the draws until
    /// the capture ends are kept but not drawn; a byte cap).
    pub fn begin_static_scene_capture_slot_with(&mut self, slot: u64, capture_view: Mat4, opts: StaticCaptureOptions) {
        self.submit();
        drop(self.retained.take_slot(slot));
        self.retained.publish(None);
        self.retained.capture_slot = slot;
        reset_capture_over_cap();
        let failed = if self.released {
            Some(CaptureFailReason::Released)
        } else if self.readback.is_some() || framework::clock::deterministic() {
            Some(CaptureFailReason::Readback)
        } else {
            None
        };
        self.retained.capture = Some(Box::new(Capture {
            view: capture_view,
            target: (self.width, self.height, self.scale),
            verts: Vec::new(),
            vert_blocks: Vec::new(),
            indices: Vec::new(),
            uniforms: Vec::new(),
            block_ids: std::collections::HashMap::new(),
            remap: Vec::new(),
            batch_blocks: 0,
            far_prims: 0,
            uv1_used: false,
            draws: Vec::new(),
            chunks: Vec::new(),
            block_vp: Vec::new(),
            block_model: Vec::new(),
            block_offset: Vec::new(),
            vps: Vec::new(),
            bytes: 0,
            light: self.retained.light,
            proj: self.retained.proj,
            opts,
            failed,
        }));
    }

    /// Draws what is queued and ends the capture; its draws go into persistent GPU buffers. True
    /// when a non-empty scene was retained: false for an empty one, one over
    /// [`MAX_RETAINED_BYTES`], one with a clear between its draws, one whose textures are gone, a
    /// singular `capture_view`, or no capture open.
    pub fn end_static_scene_capture(&mut self) -> bool {
        self.end_static_scene_capture_slot()
    }

    /// [`Self::end_static_scene_capture`]; the scene goes into the slot the capture began with,
    /// evicting least recently used slots past [`MAX_RETAINED_TOTAL_BYTES`] or
    /// [`MAX_RETAINED_SLOTS`].
    pub fn end_static_scene_capture_slot(&mut self) -> bool {
        self.end_static_scene_capture_slot_with_verdict(|_| {})
    }

    /// [`Self::end_static_scene_capture_slot`], calling `verdict` once with its answer as soon as
    /// that is known: before an accepted scene is packed and uploaded, so a caller on another
    /// thread goes on while this one does it.
    pub fn end_static_scene_capture_slot_with_verdict(&mut self, verdict: impl FnOnce(bool)) -> bool {
        self.submit();
        let Some(c) = self.retained.capture.take() else {
            verdict(false);
            return false;
        };
        let slot = self.retained.capture_slot;
        let (draws, bytes) = (c.draws.len(), c.bytes);
        let states = (c.block_ids.len(), c.batch_blocks, c.far_prims);
        let parts = [
            c.verts.len() * (if c.uv1_used { VERTEX_BYTES } else { COMPACT_VERTEX_BYTES }).trunc::<usize>(),
            std::mem::size_of_val(c.vert_blocks.as_slice()),
            std::mem::size_of_val(c.indices.as_slice()),
            std::mem::size_of_val(c.uniforms.as_slice()),
        ]
        .map(|b| mb(b as u64));
        let mut verdict = Some(verdict);
        let r = self.retain_capture(slot, *c, &mut || {
            if let Some(v) = verdict.take() {
                v(true);
            }
        });
        if let Some(v) = verdict {
            v(r.is_ok());
        }
        if framework::perf::enabled() {
            let reason = r.err().map_or_else(|| "none".to_owned(), |e| format!("{e:?}"));
            eprintln!(
                "avenue: retained-capture ok={} reason={reason} slot={slot:#x} draws={draws} bytes={:.1}MB (verts={:.1} blocks={:.1} indices={:.1} state={:.1}, {} of {} states, {} far primitives) slots={} total_mb={:.1}",
                r.is_ok(),
                mb(bytes),
                parts[0],
                parts[1],
                parts[2],
                parts[3],
                states.0,
                states.1,
                states.2,
                self.retained.slots.len(),
                mb(self.retained.total_bytes())
            );
        }
        r.is_ok()
    }

    /// The body of [`Self::end_static_scene_capture`]: the capture into GPU buffers, or why not.
    /// `accepted` runs once nothing can fail any more, before the upload.
    fn retain_capture(&mut self, slot: u64, c: Capture, accepted: &mut dyn FnMut()) -> Result<(), CaptureFailReason> {
        if let Some(reason) = c.failed {
            return Err(reason);
        }
        if self.released {
            return Err(CaptureFailReason::Released);
        }
        if c.target != (self.width, self.height, self.scale) {
            return Err(CaptureFailReason::TargetChanged);
        }
        if c.draws.is_empty() {
            return Err(CaptureFailReason::Empty);
        }
        let view_inv = invert(&c.view).ok_or(CaptureFailReason::SingularView)?;
        let mut textures: Vec<u64> = c.draws.iter().flat_map(|d| d.textures).flatten().collect();
        textures.sort_unstable();
        textures.dedup();
        if textures.iter().any(|t| !self.textures.contains_key(t)) {
            return Err(CaptureFailReason::MissingTexture);
        }
        let mut pipelines: Vec<PipelineKey> = first_seen(c.draws.iter().map(|d| d.pipeline));
        let samplers: Vec<SamplerKey> = first_seen(c.draws.iter().flat_map(|d| d.samplers));
        let tex_keys = first_seen(c.draws.iter().map(|d| (d.textures, d.samplers)));
        // A scene whose buffers pass the device limits would panic wgpu validation: leave it to the
        // normal draw path instead.
        {
            let compact = !c.uv1_used;
            let vert_bytes =
                if compact { c.verts.len() as u64 * 24 } else { std::mem::size_of_val(&c.verts[..]) as u64 };
            let index_bytes = (c.indices.len() as u64).div_ceil(2) * 4;
            let storage = std::mem::size_of_val(&c.uniforms[..]) as u64;
            let limits = self.device.limits();
            if !buffers_fit_device(
                &[vert_bytes, std::mem::size_of_val(&c.vert_blocks[..]) as u64, index_bytes, storage],
                storage,
                limits.max_buffer_size,
                u64::from(limits.max_storage_buffer_binding_size),
            ) {
                return Err(CaptureFailReason::OverDeviceLimits);
            }
        }
        // Evict first so the old scenes and the new one never sit in VRAM together.
        self.retained.make_room(slot, c.bytes);
        let textures: Arc<[u64]> = textures.into();
        self.retained.publish(Some((slot, c.bytes, &textures)));
        accepted();
        let dev = &self.device;
        let init = |label, contents: &[u8], usage| {
            dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage })
        };
        // Without uv1 in use, each vertex keeps only its first six words: lossless (the shader
        // reads the zero uv1 from `zero_uv1`) and a quarter smaller.
        let compact = !c.uv1_used;
        let vb = if compact {
            let words: Vec<u32> = c.verts.iter().flat_map(|v| v.0[..6].iter().copied()).collect();
            init("retained vertices", bytemuck::cast_slice(&words), wgpu::BufferUsages::VERTEX)
        } else {
            init("retained vertices", bytemuck::cast_slice(&c.verts), wgpu::BufferUsages::VERTEX)
        };
        let zero_uv1 = compact.then(|| init("retained zero uv1", &[0; 8], wgpu::BufferUsages::VERTEX));
        let mut draws = c.draws;
        if compact {
            for d in &mut draws {
                d.pipeline.compact = true;
            }
            for p in &mut pipelines {
                p.compact = true;
            }
        }
        let db = init("retained blocks", bytemuck::cast_slice(&c.vert_blocks), wgpu::BufferUsages::VERTEX);
        // An index buffer's size is a multiple of four bytes: an odd count gets one unread index.
        let mut indices = c.indices;
        if indices.len() % 2 == 1 {
            indices.push(0);
        }
        let ib = init("retained indices", bytemuck::cast_slice(&indices), wgpu::BufferUsages::INDEX);
        let ub = init("retained state", bytemuck::cast_slice(&c.uniforms), wgpu::BufferUsages::STORAGE);
        let camera = init(
            "retained camera",
            &camera_bytes(&IDENTITY, &IDENTITY, false, false, None),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let group = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("retained scene"),
            layout: &self.uniform_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: camera.as_entire_binding() },
            ],
        });
        // The spatial index a replay tests before the chunks: every chunk against the camera, the
        // casters against the light. Plants cast from cards the shaders shape around their foot and
        // crown, so they are never ruled out for the light.
        let tiles = TileIndex::build(&c.chunks, &view_inv, 0.0, |k| {
            if k.vp == NO_BOUNDS { TileRole::Always } else { TileRole::Tiled { vp: k.vp, offset: k.offset } }
        });
        let caster_tiles = TileIndex::build(&c.chunks, &view_inv, CASTER_SLACK, |k| {
            let d = &draws[k.draw as usize];
            if !d.casts() {
                TileRole::Skip
            } else if k.vp == NO_BOUNDS || matches!(d.class, DrawClass::Flora | DrawClass::GroundCover) {
                TileRole::Always
            } else {
                TileRole::Tiled { vp: 0, offset: false }
            }
        });
        let scene = Scene {
            view: c.view,
            view_inv,
            target: c.target,
            vb,
            db,
            ib,
            zero_uv1,
            _ub: ub,
            camera,
            group,
            draws,
            chunks: c.chunks,
            vps: c.vps,
            tiles,
            caster_tiles,
            shadow_key: None,
            textures,
            pipelines,
            samplers,
            tex_keys,
            bytes: c.bytes,
            light: c.light,
            replay: ReplayCache::default(),
        };
        let last_used = self.retained.tick();
        self.retained.slots.push(Slot { key: slot, scene, last_used });
        self.retained.publish(None);
        Ok(())
    }

    /// Whether slot [`DEFAULT_SLOT`] holds a scene.
    pub fn has_retained_static_scene(&self) -> bool {
        self.has_retained_static_scene_slot(DEFAULT_SLOT)
    }

    /// Whether slot `slot` holds a scene.
    pub fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        self.retained.slot(slot).is_some()
    }

    /// The VRAM every retained scene takes together (0 without one).
    pub fn retained_static_scene_bytes(&self) -> u64 {
        self.retained.total_bytes()
    }

    /// How many slots hold a scene.
    pub fn retained_static_scene_slots(&self) -> usize {
        self.retained.slots.len()
    }

    /// Drops every retained scene (their GPU buffers go with them) and any capture in progress.
    pub fn invalidate_static_scene(&mut self) {
        self.retained.slots.clear();
        self.retained.publish(None);
        if let Some(c) = self.retained.capture.as_deref_mut() {
            c.fail(CaptureFailReason::MissingTexture);
        }
    }

    /// Drops slot `slot`'s scene, and the capture in progress when it goes into that slot; the
    /// other slots stay.
    pub fn invalidate_static_scene_slot(&mut self, slot: u64) {
        drop(self.retained.take_slot(slot));
        self.retained.publish(None);
        if self.retained.capture_slot == slot
            && let Some(c) = self.retained.capture.as_deref_mut()
        {
            c.fail(CaptureFailReason::MissingTexture);
        }
    }

    /// Whether a replay skips the parts of a scene that are wholly off the target from its camera
    /// (on by default). Off, every replay draws the whole scene: the reference the culled replay
    /// must match pixel for pixel.
    pub fn set_static_scene_culling(&mut self, on: bool) {
        self.retained.cull_off = !on;
    }

    /// Whether a scene whose replay repeats the draws of its replay before is drawn from draw bundles recorded
    /// once (on by default): the same draws, in the same order, under the same scissor boxes. Off, every replay
    /// encodes each draw: the reference the bundled replay must match byte for byte.
    pub fn set_static_scene_bundles(&mut self, on: bool) {
        self.retained.bundles_off = !on;
    }

    /// Cached texture groups or pipelines were dropped: every scene finds what its draws use again at its next
    /// replay, and records its draw bundles again (a bundle holds the groups it was recorded with).
    pub(super) fn forget_replay_bindings(&mut self) {
        self.retained.bindings_gen += 1;
    }

    /// What the last replay drew and skipped.
    pub fn static_scene_replay_stats(&self) -> StaticReplayStats {
        self.retained.last_replay
    }

    /// Whether the live-only sharp mip bias applies (`CameraOverride.on.y`): never in deterministic
    /// runs or inside a readback scope (F5, thumbnails, snapshots), which sample exactly as
    /// `textureSample`.
    pub(super) fn live_sharp_mip(&self) -> bool {
        self.readback.is_none() && !framework::clock::deterministic()
    }

    /// The retained scene drawn from `new_view` / `new_proj` (GL eye and clip space, column-major)
    /// into the current target, after what is queued, with the target's colour and depth as they
    /// are (the caller clears first, as before a normal redraw). Every vertex, block and index
    /// comes from VRAM; per replay the CPU writes one 144-byte camera block and tests the scene's
    /// ground tiles, then the chunks of the tiles cut by an edge, against the new camera (its sides,
    /// its near and far planes and [`Self::set_static_scene_max_distance`]), skipping what is wholly
    /// off the target. The shadow map pass draws the casters inside the light's view (one off the
    /// target may shade what is on it), and none while the map still holds them from an earlier
    /// replay. False (nothing drawn; the caller draws the scene itself) without a scene, in
    /// deterministic runs, inside a readback scope (F5), during a capture, without a context, or
    /// when a texture the scene samples was dropped (the scene is then dropped too). Slot
    /// [`DEFAULT_SLOT`].
    pub fn replay_static_scene(&mut self, new_view: Mat4, new_proj: Mat4) -> bool {
        self.replay_static_scene_slot(DEFAULT_SLOT, new_view, new_proj)
    }

    /// [`Self::replay_static_scene`] of slot `slot`; a stale slot (other target, a dropped texture)
    /// is dropped alone.
    pub fn replay_static_scene_slot(&mut self, slot: u64, new_view: Mat4, new_proj: Mat4) -> bool {
        self.replay_static_scene_slot_with_verdict(slot, new_view, new_proj, |_| {})
    }

    /// [`Self::replay_static_scene_slot`], calling `verdict` once with its answer as soon as that
    /// is known: before an accepted replay is culled and encoded.
    pub fn replay_static_scene_slot_with_verdict(
        &mut self,
        slot: u64,
        new_view: Mat4,
        new_proj: Mat4,
        verdict: impl FnOnce(bool),
    ) -> bool {
        let ok = self.replay_accepts(slot);
        verdict(ok);
        if ok {
            self.replay_accepted(&[StaticSlotReplay { slot, view: new_view, proj: new_proj }]);
        }
        ok
    }

    /// [`Self::replay_static_scene_slot`] of every entry of `replays`, in order, with one command
    /// encoder and one submission: one shadow pass for all their casters, then one pass drawing
    /// every scene. Answers, per entry, whether it was drawn (false where
    /// `replay_static_scene_slot` would answer false; the others are drawn all the same). A slot
    /// named twice is drawn twice, each time from its own camera; the second time starts a
    /// submission of its own, since a scene holds one camera per submission.
    /// [`Self::static_scene_replay_stats`] then adds up every scene drawn.
    pub fn replay_static_scene_slots(&mut self, replays: &[StaticSlotReplay]) -> Vec<bool> {
        let mut answers = Vec::new();
        self.replay_static_scene_slots_with_verdict(replays, |drawn| answers = drawn);
        answers
    }

    /// [`Self::replay_static_scene_slots`], calling `verdict` once with its answers as soon as
    /// they are known: before the accepted replays are culled and encoded.
    pub fn replay_static_scene_slots_with_verdict(
        &mut self,
        replays: &[StaticSlotReplay],
        verdict: impl FnOnce(Vec<bool>),
    ) {
        let drawn: Vec<bool> = replays.iter().map(|p| self.replay_accepts(p.slot)).collect();
        let accepted: Vec<StaticSlotReplay> =
            replays.iter().zip(&drawn).filter(|&(_, &ok)| ok).map(|(p, _)| *p).collect();
        verdict(drawn);
        if !accepted.is_empty() {
            self.replay_accepted(&accepted);
        }
    }

    /// The farthest from a perspective replay's eye, in capture eye space units (metres in a city),
    /// a chunk is drawn: one wholly farther is skipped. Meant for where the horizon fog is total, so
    /// a skipped chunk would only have drawn the fog's colour. None (the default), a limit that is
    /// not a positive number, an orthographic replay or a replay whose eye cannot be placed skip
    /// nothing for distance.
    pub fn set_static_scene_max_distance(&mut self, metres: Option<f32>) {
        self.retained.max_distance = metres.filter(|m| m.is_finite() && *m > 0.0);
    }

    /// The ground tiles slot `slot`'s scene stands over (where its chunks' centres are), sorted;
    /// empty without a scene. A part the CPU cannot place is on none of them
    /// ([`Self::static_scene_slot_overlaps`] counts it everywhere).
    pub fn static_scene_tiles(&self, slot: u64) -> Vec<SceneTile> {
        let Some(s) = self.retained.slot(slot) else { return Vec::new() };
        let mut tiles: Vec<SceneTile> = s.scene.tiles.tiles.iter().map(|t| t.at).collect();
        tiles.sort_unstable();
        tiles.dedup();
        tiles
    }

    /// Whether slot `slot`'s scene may draw over the ground rectangle `min`..`max` (world x and z):
    /// the box of one of its chunks reaches over it, or the scene has a part the CPU cannot place.
    /// False without a scene.
    pub fn static_scene_slot_overlaps(&self, slot: u64, min: [f32; 2], max: [f32; 2]) -> bool {
        self.retained.slot(slot).is_some_and(|s| s.scene.overlaps([min[0], min[1], max[0], max[1]]))
    }

    /// Drops every resident scene that may draw over the ground rectangle `min`..`max` (world x
    /// and z; [`Self::static_scene_slot_overlaps`]) and answers how many; the others stay. A
    /// capture in progress is left alone.
    pub fn invalidate_static_scene_overlapping(&mut self, min: [f32; 2], max: [f32; 2]) -> usize {
        let ground = [min[0], min[1], max[0], max[1]];
        let before = self.retained.slots.len();
        self.retained.slots.retain(|s| !s.scene.overlaps(ground));
        let dropped = before - self.retained.slots.len();
        if dropped > 0 {
            self.retained.publish(None);
        }
        dropped
    }

    /// The shadow map may no longer hold what replays drew into it (a new light matrix clears it
    /// before its next pass, whichever draw runs that pass): every scene draws its casters again at
    /// its next replay.
    pub(super) fn forget_retained_shadow_casters(&mut self) {
        self.retained.shadow_map_gen += 1;
    }

    /// Whether slot `slot` can be replayed now: false without its scene, in deterministic runs,
    /// inside a readback scope, during a capture or without a context, and when the scene is stale
    /// (another target, a dropped texture), which drops it.
    fn replay_accepts(&mut self, slot: u64) -> bool {
        if !self.has_retained_static_scene_slot(slot)
            || self.retained.capture.is_some()
            || self.readback.is_some()
            || self.released
            || framework::clock::deterministic()
        {
            return false;
        }
        let current = (self.width, self.height, self.scale);
        let stale = self.retained.slot(slot).is_some_and(|s| {
            s.scene.target != current || s.scene.textures.iter().any(|t| !self.textures.contains_key(t))
        });
        if stale {
            self.invalidate_static_scene_slot(slot);
            return false;
        }
        true
    }

    /// Draws `replays` (each accepted by [`Self::replay_accepts`]) after what is queued: one
    /// submission per run of distinct slots.
    fn replay_accepted(&mut self, replays: &[StaticSlotReplay]) {
        self.submit();
        let t0 = std::time::Instant::now();
        let mut total = StaticReplayStats::default();
        let mut start = 0;
        while start < replays.len() {
            let mut end = start + 1;
            while end < replays.len() && replays[start..end].iter().all(|p| p.slot != replays[end].slot) {
                end += 1;
            }
            self.encode_replays(&replays[start..end], &mut total);
            start = end;
        }
        self.retained.last_replay = total;
        let ns = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.stats.submit_ns += ns;
        if framework::perf::enabled() {
            let r = &mut self.retained;
            r.replay_hits += 1;
            r.replay_ns = r.replay_ns.saturating_add(ns);
            if r.replay_hits >= REPLAY_LOG_EVERY {
                let avg_ms = r.replay_ns.to_f64_lossy() / f64::from(r.replay_hits) / 1e6;
                let total_mb = mb(r.total_bytes());
                eprintln!(
                    "avenue: retained-replay hits={} avg={avg_ms:.2}ms draws={} chunks={} culled={} slot={:#x} slots={} total_mb={total_mb:.1} replayed={} tiles={} tiles_culled={} tiles_inside={} shadow_skipped={} casters_culled={}",
                    r.replay_hits,
                    total.gpu_draws,
                    total.chunks,
                    total.culled,
                    replays[0].slot,
                    r.slots.len(),
                    total.slots,
                    total.tiles,
                    total.tiles_culled,
                    total.tiles_inside,
                    total.shadow_skipped,
                    total.casters_culled
                );
                r.replay_hits = 0;
                r.replay_ns = 0;
            }
        }
    }

    /// Encodes `replays` (accepted, no slot twice) into one command encoder and submits it: one
    /// shadow pass with the casters the map does not hold yet, then one pass drawing every scene.
    /// Adds what was drawn and skipped to `total`.
    fn encode_replays(&mut self, replays: &[StaticSlotReplay], total: &mut StaticReplayStats) {
        let mut taken: Vec<(StaticSlotReplay, Slot)> =
            replays.iter().filter_map(|p| Some((*p, self.retained.take_slot(p.slot)?))).collect();
        // The taken scenes are out of `retained.slots`: their groups are kept by hand.
        self.trim_tex_groups_keeping(taken.iter().flat_map(|(_, s)| s.scene.tex_keys.iter().copied()));
        // What the draws use is made once per binding generation: nothing was dropped since, so it is all there.
        let bindings_gen = self.retained.bindings_gen;
        for (_, s) in &mut taken {
            let scene = &mut s.scene;
            if scene.replay.bindings_gen == Some(bindings_gen) {
                continue;
            }
            for &k in &scene.pipelines {
                self.pipeline(k);
            }
            for &k in &scene.samplers {
                self.sampler(k);
            }
            for &key in &scene.tex_keys {
                self.ensure_tex_group(key);
            }
            scene.replay.bindings_gen = Some(bindings_gen);
        }
        let sharp = self.live_sharp_mip();
        // Live only, like every replay: deterministic runs and readback scopes draw the game's own draws.
        let bundles_on = !self.retained.bundles_off && self.readback.is_none() && !framework::clock::deterministic();
        let cull = !self.retained.cull_off;
        let max_distance = self.retained.max_distance;
        // A map waiting for a clear loses what it held: no scene's casters are in it any more.
        let shadow_on = self.shaders.shadow_caster(false).is_some();
        let clear = shadow_on && self.shaders.shadow_needs_clear();
        if clear {
            self.retained.shadow_map_gen += 1;
        }
        let light = self.shaders.light_vp().filter(|_| shadow_on);
        let inv_view = self.shaders.frame_block().inv_view;
        let map_gen = self.retained.shadow_map_gen;
        let mut vis = std::mem::take(&mut self.retained.vis);
        let mut scratch = std::mem::take(&mut self.retained.runs);
        let mut caster_runs = std::mem::take(&mut self.retained.caster_runs);
        caster_runs.clear();
        // Per scene: where its casters are in `caster_runs`, and whether its bundles draw it.
        let mut per_scene = Vec::with_capacity(taken.len());
        let mut gpu_draws = 0u64;
        for (p, s) in &mut taken {
            let scene = &mut s.scene;
            // The same camera keeps every vertex where the capture drew it: an exact identity (no
            // rounding from the inverse).
            let delta = if p.view == scene.view { IDENTITY } else { mul(&p.view, &scene.view_inv) };
            let relight = relight_scale(scene.light, self.retained.light);
            let n = scene.chunks.len();
            let mut stats = StaticReplayStats {
                chunks: n as u64,
                unbounded: scene.tiles.always.len() as u64,
                slots: 1,
                ..StaticReplayStats::default()
            };
            // The camera block the GPU holds stays: only a new one is written.
            let camera = camera_bytes(&delta, &p.proj, true, sharp, relight);
            if scene.replay.camera != Some(camera) {
                // A replay of the scene still waiting reads the old block: it goes out before the write.
                self.flush_pending();
                self.queue.write_buffer(&scene.camera, 0, &camera);
                scene.replay.camera = Some(camera);
                stats.camera_writes = 1;
            }
            // The culled draws depend only on the scene and `key`: the same key, the same draws.
            let key = CullKey::new(&delta, &p.proj, max_distance, cull);
            if scene.replay.cull == Some(key) {
                stats.cull_reused = 1;
                scene.replay.runs_repeated = true;
            } else {
                let mut found = StaticReplayStats::default();
                if cull {
                    let view = ViewCull::new(&scene.vps, &delta, &p.proj, max_distance);
                    (found.tiles, found.tiles_culled, found.tiles_inside) =
                        scene
                            .tiles
                            .mark(&scene.chunks, &mut vis, |vp, offset, min, max| view.overlap(vp, offset, min, max));
                } else {
                    scene.tiles.mark_all(n, &mut vis);
                }
                scratch.clear();
                found.culled = n as u64 - marked_runs(&scene.chunks, &vis, &mut scratch);
                found.gpu_draws = scratch.len() as u64;
                let cache = &mut scene.replay;
                let repeated = cache.cull.is_some() && scratch == cache.runs;
                std::mem::swap(&mut cache.runs, &mut scratch);
                cache.cull = Some(key);
                cache.cull_stats = found;
                cache.runs_repeated = repeated;
                if !repeated {
                    cache.bundles = None;
                }
            }
            let found = &scene.replay.cull_stats;
            (stats.tiles, stats.tiles_culled, stats.tiles_inside) =
                (found.tiles, found.tiles_culled, found.tiles_inside);
            (stats.culled, stats.gpu_draws) = (found.culled, found.gpu_draws);
            gpu_draws += stats.gpu_draws;
            // Draws that repeat the replay before are drawn from bundles, recorded once while what they bind stays.
            let mut bundled = false;
            if bundles_on && scene.replay.runs_repeated {
                let frame = self.shaders.frame_bind_group_if_any();
                let fresh = scene.replay.bundles.as_ref().is_some_and(|b| {
                    b.bindings_gen == bindings_gen && b.frame.as_ref().is_none_or(|f| Some(f) == frame)
                });
                if !fresh {
                    scene.replay.bundles = self.record_scene_bundles(scene, bindings_gen);
                    stats.bundle_records = u64::from(scene.replay.bundles.is_some());
                }
                bundled = scene.replay.bundles.is_some();
                stats.bundled = u64::from(bundled);
            }
            let caster_start = caster_runs.len();
            if let Some(light_vp) = light.filter(|_| scene.caster_tiles.len() > 0) {
                let key = ShadowKey::new(map_gen, &light_vp, &inv_view, &p.view);
                if scene.shadow_key == Some(key) {
                    stats.shadow_skipped = 1;
                } else {
                    if cull {
                        // Capture eye space to the light's clip space, as the caster stage takes it.
                        let planes = light_planes(&mul(&light_vp, &mul(&inv_view, &delta)));
                        let _ = scene
                            .caster_tiles
                            .mark(&scene.chunks, &mut vis, |_, _, min, max| plane_overlap(&planes, min, max));
                    } else {
                        scene.caster_tiles.mark_all(n, &mut vis);
                    }
                    stats.casters_culled =
                        scene.caster_tiles.len() - marked_runs(&scene.chunks, &vis, &mut caster_runs);
                    scene.shadow_key = Some(key);
                }
            }
            per_scene.push((caster_start..caster_runs.len(), bundled));
            total.add(&stats);
        }
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let index_format = wgpu::IndexFormat::Uint16;
        if (clear || !caster_runs.is_empty())
            && let Some((_, caster_group, map)) = self.shaders.shadow_caster(false)
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("retained shadow map"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: map,
                    depth_ops: Some(wgpu::Operations {
                        load: if clear { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut bound_tex = None;
            for ((_, s), (casters, _)) in taken.iter().zip(&per_scene) {
                let scene = &s.scene;
                let Some((caster, _, _)) = self.shaders.shadow_caster(scene.zero_uv1.is_some()) else { continue };
                if casters.is_empty() {
                    continue;
                }
                pass.set_pipeline(caster);
                pass.set_bind_group(0, &scene.group, &[]);
                pass.set_bind_group(2, caster_group, &[]);
                pass.set_vertex_buffer(0, scene.vb.slice(..));
                pass.set_vertex_buffer(1, scene.db.slice(..));
                if let Some(zero) = &scene.zero_uv1 {
                    pass.set_vertex_buffer(2, zero.slice(..));
                }
                pass.set_index_buffer(scene.ib.slice(..), index_format);
                // Each caster's textures, for its alpha test.
                for &(draw, first_index, index_count) in &caster_runs[casters.clone()] {
                    let d = &scene.draws[draw as usize];
                    let tex_key = (d.textures, d.samplers);
                    if bound_tex != Some(tex_key) {
                        pass.set_bind_group(1, &self.tex_groups[&tex_key], &[]);
                        bound_tex = Some(tex_key);
                    }
                    pass.draw_indexed(first_index..first_index + index_count, d.base_vertex.cast_signed(), 0..1);
                }
                self.stats.shadow_casters += casters.len() as u64;
            }
            drop(pass);
            self.stats.shadow_passes += 1;
            if clear {
                self.shaders.take_shadow_clear();
            }
        }
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("retained scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut bound_pipeline: Option<PipelineKey> = None;
            let mut bound_tex = None;
            let mut bound_scissor: Option<[u32; 4]> = None;
            let mut bound_frame = false;
            for ((_, s), &(_, bundled)) in taken.iter().zip(&per_scene) {
                let scene = &s.scene;
                self.stats.uniform_binds += 1;
                if bundled && let Some(b) = &scene.replay.bundles {
                    for (sc, bundle) in &b.runs {
                        if bound_scissor != Some(*sc) {
                            pass.set_scissor_rect(sc[0], sc[1], sc[2], sc[3]);
                            bound_scissor = Some(*sc);
                        }
                        pass.execute_bundles(std::iter::once(bundle));
                    }
                    self.stats.tex_binds += b.tex_binds;
                    // Bundles leave the pass without a pipeline, bind groups or buffers; the scissor box stays.
                    (bound_pipeline, bound_tex, bound_frame) = (None, None, false);
                    continue;
                }
                pass.set_vertex_buffer(0, scene.vb.slice(..));
                pass.set_vertex_buffer(1, scene.db.slice(..));
                if let Some(zero) = &scene.zero_uv1 {
                    pass.set_vertex_buffer(2, zero.slice(..));
                }
                pass.set_index_buffer(scene.ib.slice(..), index_format);
                pass.set_bind_group(0, &scene.group, &[]);
                for &(draw, first_index, index_count) in &scene.replay.runs {
                    let d = &scene.draws[draw as usize];
                    if bound_pipeline != Some(d.pipeline) {
                        pass.set_pipeline(&self.pipelines[&d.pipeline]);
                        bound_pipeline = Some(d.pipeline);
                    }
                    if d.pipeline.modded && !bound_frame {
                        pass.set_bind_group(2, self.shaders.frame_bind_group(), &[]);
                        bound_frame = true;
                    }
                    let tex_key = (d.textures, d.samplers);
                    if bound_tex != Some(tex_key) {
                        pass.set_bind_group(1, &self.tex_groups[&tex_key], &[]);
                        bound_tex = Some(tex_key);
                        self.stats.tex_binds += 1;
                    }
                    if bound_scissor != Some(d.scissor) {
                        let sc = d.scissor;
                        pass.set_scissor_rect(sc[0], sc[1], sc[2], sc[3]);
                        bound_scissor = Some(sc);
                    }
                    pass.draw_indexed(first_index..first_index + index_count, d.base_vertex.cast_signed(), 0..1);
                }
            }
        }
        self.stats.gpu_draws += gpu_draws;
        for (_, s) in taken {
            let last_used = self.retained.tick();
            self.retained.slots.push(Slot { last_used, ..s });
        }
        self.retained.vis = vis;
        self.retained.runs = scratch;
        self.retained.caster_runs = caster_runs;
        self.queue_submit(enc);
    }

    /// `scene`'s main pass draws of its last replay ([`ReplayCache::runs`], their pipelines, samplers and texture
    /// groups made) recorded into one draw bundle per run of draws under one scissor box, each bundle binding the
    /// scene's buffers and group 0 itself. None when the draws go through more than [`MAX_SCENE_BUNDLES`] scissor
    /// boxes: those are encoded draw by draw.
    fn record_scene_bundles(&self, scene: &Scene, bindings_gen: u64) -> Option<SceneBundles> {
        let runs = &scene.replay.runs;
        let scissor = |r: &Run| scene.draws[r.0 as usize].scissor;
        let boxes = 1 + runs.windows(2).filter(|w| scissor(&w[0]) != scissor(&w[1])).count();
        if boxes > MAX_SCENE_BUNDLES {
            return None;
        }
        let mut out = SceneBundles { bindings_gen, frame: None, runs: Vec::with_capacity(boxes), tex_binds: 0 };
        for group in runs.chunk_by(|a, b| scissor(a) == scissor(b)) {
            let mut enc = self.device.create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                label: Some("retained scene"),
                color_formats: &[Some(COLOR_FORMAT)],
                depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                    format: DEPTH_FORMAT,
                    depth_read_only: false,
                    stencil_read_only: true,
                }),
                sample_count: 1,
                multiview: None,
            });
            enc.set_vertex_buffer(0, scene.vb.slice(..));
            enc.set_vertex_buffer(1, scene.db.slice(..));
            if let Some(zero) = &scene.zero_uv1 {
                enc.set_vertex_buffer(2, zero.slice(..));
            }
            enc.set_index_buffer(scene.ib.slice(..), wgpu::IndexFormat::Uint16);
            enc.set_bind_group(0, &scene.group, &[]);
            let mut bound_pipeline: Option<PipelineKey> = None;
            let mut bound_tex = None;
            let mut bound_frame = false;
            for &(draw, first_index, index_count) in group {
                let d = &scene.draws[draw as usize];
                if bound_pipeline != Some(d.pipeline) {
                    enc.set_pipeline(&self.pipelines[&d.pipeline]);
                    bound_pipeline = Some(d.pipeline);
                }
                if d.pipeline.modded && !bound_frame {
                    let frame = self.shaders.frame_bind_group();
                    enc.set_bind_group(2, frame, &[]);
                    out.frame = Some(frame.clone());
                    bound_frame = true;
                }
                let tex_key = (d.textures, d.samplers);
                if bound_tex != Some(tex_key) {
                    enc.set_bind_group(1, &self.tex_groups[&tex_key], &[]);
                    bound_tex = Some(tex_key);
                    out.tex_binds += 1;
                }
                enc.draw_indexed(first_index..first_index + index_count, d.base_vertex.cast_signed(), 0..1);
            }
            let bundle = enc.finish(&wgpu::RenderBundleDescriptor { label: Some("retained scene") });
            out.runs.push((group.first().map_or([0; 4], scissor), bundle));
        }
        Some(out)
    }

    /// Whether a capture in progress keeps its draws out of the target
    /// ([`StaticCaptureOptions::offscreen`]).
    pub(super) fn capturing_offscreen(&self) -> bool {
        self.retained.capture.as_deref().is_some_and(|c| c.opts.offscreen)
    }

    /// Appends a batch being submitted to the capture in progress (`encode_batch`); nothing without
    /// one.
    pub(super) fn capture_batch(
        &mut self,
        ops: &[Op],
        verts: &[CanonicalVertex],
        blocks: &[u32],
        indices: &[u32],
        uniforms: &[u32],
    ) {
        let current = (self.width, self.height, self.scale);
        let in_readback = self.readback.is_some();
        let Some(c) = self.retained.capture.as_deref_mut() else { return };
        // A capture that failed (over its cap included) keeps nothing more.
        if c.failed.is_some() {
            return;
        }
        if in_readback {
            c.fail(CaptureFailReason::Readback);
            return;
        }
        if c.target != current {
            c.fail(CaptureFailReason::TargetChanged);
            return;
        }
        // The batch's state blocks as the scene's: a state the scene already holds is not kept
        // twice. A draw's model transform moves into its vertices where it can ([`bake_modelview`]),
        // so draws that differ only in where their model stands share one state.
        let mut new_blocks = 0u64;
        let mut bakes: Vec<Option<[f64; 16]>> = Vec::with_capacity(uniforms.len() / BLOCK_WORDS);
        let block_map: Vec<u32> = uniforms
            .as_chunks::<BLOCK_WORDS>()
            .0
            .iter()
            .map(|b| {
                let mut b = *b;
                keep_depth_offset(&mut b, c.proj.as_ref());
                let bake = bake_modelview(&mut b);
                // A replay bounds vertices in capture eye space: a baked block's are there, and
                // those of a block that kept an affine modelview get there through it.
                let model = if bake.is_some() { None } else { affine_modelview(&b) };
                let vp: [f32; 4] = std::array::from_fn(|i| f32::from_bits(b[BLOCK_VP + i]));
                let bounded = (bake.is_some() || model.is_some()) && vp.iter().all(|v| v.is_finite());
                bakes.push(bake);
                let next = c.block_ids.len().trunc::<u32>();
                *c.block_ids.entry(b).or_insert_with(|| {
                    new_blocks += 1;
                    c.uniforms.extend_from_slice(&b);
                    c.block_model.push(model);
                    c.block_offset.push(b[..16].iter().any(|&w| f32::from_bits(w) != 0.0));
                    c.block_vp.push(if bounded {
                        let at = c.vps.iter().position(|v| v.map(f32::to_bits) == vp.map(f32::to_bits));
                        at.unwrap_or_else(|| {
                            c.vps.push(vp);
                            c.vps.len() - 1
                        })
                        .trunc::<u32>()
                    } else {
                        NO_BOUNDS
                    });
                    next
                })
            })
            .collect();
        c.batch_blocks += block_map.len() as u64;
        // The vertices an index names, numbered in the order the draws first read them; the rest of
        // each draw's vertex list is not kept.
        let vbase = c.verts.len();
        c.remap.clear();
        c.remap.resize(verts.len(), u32::MAX);
        let mut widen = false;
        for &i in indices {
            let i = i as usize;
            if c.remap[i] == u32::MAX {
                c.remap[i] = c.verts.len().trunc::<u32>();
                let block = blocks[i] as usize;
                let mut v = verts[i];
                if let Some(m) = &bakes[block] {
                    transform_position(m, &mut v);
                }
                c.verts.push(v);
                c.vert_blocks.push(block_map[block]);
                widen |= !c.uv1_used && uses_uv1(&v);
            }
        }
        // Vertices are counted at their kept size: 24 bytes until one uses uv1, then 32 for all.
        let vert_bytes = if c.uv1_used || widen { VERTEX_BYTES } else { COMPACT_VERTEX_BYTES };
        let add = (c.verts.len() - vbase) as u64 * (vert_bytes + 4)
            + indices.len() as u64 * 2
            + new_blocks * (BLOCK_WORDS as u64 * 4)
            + if widen { vbase as u64 * (VERTEX_BYTES - COMPACT_VERTEX_BYTES) } else { 0 };
        c.bytes += add;
        c.uv1_used |= widen;
        if c.bytes > c.opts.max_bytes {
            c.failed = Some(CaptureFailReason::OverCap);
            signal_capture_over_cap();
            c.verts.clear();
            c.vert_blocks.clear();
            c.uniforms.clear();
            c.indices = Vec::new();
            c.draws = Vec::new();
            c.chunks = Vec::new();
            return;
        }
        for op in ops {
            match op {
                // A clear before the scene's first draw is the caller's to repeat before a replay; one
                // between its draws cannot be replayed.
                Op::Clear { .. } => {
                    if !c.draws.is_empty() {
                        c.fail(CaptureFailReason::MidClear);
                        return;
                    }
                }
                Op::Draw { pipeline, textures, samplers, scissor, class, first_index, index_count } => {
                    let per = match pipeline.topology {
                        0 => 1,
                        1 => 2,
                        _ => 3,
                    };
                    let list = &indices[*first_index as usize..(*first_index + *index_count) as usize];
                    // Whole primitives go to the draw before while its base vertex reaches them
                    // with 16 bits; past that a new draw starts at the primitive's lowest vertex.
                    for prim in list.chunks_exact(per) {
                        let ids = [0, 1, 2].map(|k| c.remap[prim[k.min(per - 1)] as usize]);
                        let mut ids = ids;
                        let (mut lo, mut hi) =
                            (ids.iter().copied().min().unwrap_or(0), ids.iter().copied().max().unwrap_or(0));
                        if hi - lo > MAX_SHORT_INDEX {
                            // Its vertices are too far apart for 16 bits: it gets its own copies.
                            lo = c.verts.len().trunc::<u32>();
                            for id in &mut ids[..per] {
                                let (v, b) = (c.verts[*id as usize], c.vert_blocks[*id as usize]);
                                *id = c.verts.len().trunc::<u32>();
                                c.verts.push(v);
                                c.vert_blocks.push(b);
                            }
                            hi = lo + per.trunc::<u32>() - 1;
                            c.bytes += per as u64 * (vert_bytes + 4);
                            c.far_prims += 1;
                        }
                        let mut d = RetainedDraw {
                            pipeline: *pipeline,
                            textures: *textures,
                            samplers: *samplers,
                            scissor: *scissor,
                            class: *class,
                            first_index: c.indices.len().trunc::<u32>(),
                            index_count: per.trunc::<u32>(),
                            base_vertex: lo,
                        };
                        if let Some(last) = c.draws.last()
                            && lo >= last.base_vertex
                            && hi - last.base_vertex <= MAX_SHORT_INDEX
                        {
                            d.base_vertex = last.base_vertex;
                        }
                        c.indices.extend(ids[..per].iter().map(|&i| (i - d.base_vertex).trunc::<u16>()));
                        if !c.draws.last_mut().is_some_and(|last| last.merge(&d)) {
                            c.draws.push(d);
                        }
                        let draw = (c.draws.len() - 1).trunc::<u32>();
                        let (vp, offset, min, max) = prim_bounds(
                            &ids[..per],
                            &c.verts,
                            &c.vert_blocks,
                            &c.block_vp,
                            &c.block_model,
                            &c.block_offset,
                        )
                        .unwrap_or((NO_BOUNDS, false, [0.0; 3], [0.0; 3]));
                        if !c.chunks.last_mut().is_some_and(|k| k.join(draw, vp, offset, min, max, d.index_count)) {
                            c.chunks.push(Chunk {
                                draw,
                                first_index: d.first_index,
                                index_count: d.index_count,
                                vp,
                                offset,
                                min,
                                max,
                            });
                        }
                    }
                }
            }
        }
    }

    /// Makes the texture bind group of `key` (textures, samplers) unless it is cached; the samplers
    /// must exist.
    pub(super) fn ensure_tex_group(&mut self, key: ([Option<u64>; 2], [SamplerKey; 2])) {
        if self.tex_groups.touch(&key) {
            return;
        }
        let (textures, samplers) = key;
        let view = |t: Option<u64>| t.and_then(|id| self.textures.get(&id)).map_or(&self.white_view, |g| &g.view);
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.tex_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view(textures[0])) },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.samplers[&samplers[0]]),
                },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(view(textures[1])) },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.samplers[&samplers[1]]),
                },
            ],
        });
        self.tex_groups.insert(key, bg);
    }

    /// Past the texture group cache's limit, drops the groups no resident retained scene uses and no recent draw
    /// asked for. A resident scene's groups always stay, so its recorded bundles and binding generation stay valid.
    pub(super) fn trim_tex_groups(&mut self) {
        self.trim_tex_groups_keeping(std::iter::empty());
    }

    /// [`Self::trim_tex_groups`], also keeping the groups of `extra` (scenes taken out of their slots).
    fn trim_tex_groups_keeping(&mut self, extra: impl Iterator<Item = ([Option<u64>; 2], [SamplerKey; 2])>) {
        if !self.tex_groups.over_limit() {
            return;
        }
        let resident: std::collections::HashSet<_> =
            self.retained.slots.iter().flat_map(|s| s.scene.tex_keys.iter().copied()).chain(extra).collect();
        self.tex_groups.sweep(|k| resident.contains(k));
    }

    /// Drops the retained scenes that sample any of `uids` (their GPU copies were dropped); the
    /// others stay. A capture in progress declines at its end if it sampled one
    /// (`MissingTexture`).
    /// Publishes the residency again only when a scene was dropped: an idle present takes no lock.
    pub(super) fn retained_forget_textures(&mut self, uids: &[u64]) {
        if uids.is_empty() || self.retained.slots.is_empty() {
            return;
        }
        let mut dead = uids.to_vec();
        dead.sort_unstable();
        dead.dedup();
        let before = self.retained.slots.len();
        self.retained.slots.retain(|s| !sorted_share_any(&s.scene.textures, &dead));
        if self.retained.slots.len() != before {
            self.retained.publish(None);
        }
    }
}

#[cfg(test)]
mod tests {
    /// The distinct pipelines, samplers and texture keys of a scene keep first-appearance order:
    /// the same lists the linear `contains` scan produced.
    #[test]
    fn first_seen_matches_the_linear_scan_order() {
        let items: Vec<(u64, u64)> = (0..5000u64).map(|i| ((i * 7919) % 131, (i * 31) % 3)).collect();
        let mut reference = Vec::new();
        for v in &items {
            if !reference.contains(v) {
                reference.push(*v);
            }
        }
        assert_eq!(super::first_seen(items.iter().copied()), reference);
        assert_eq!(super::first_seen([3, 1, 3, 2, 1]), [3, 1, 2]);
    }

    /// The published residency answers for the slots set last, and drops what the caller forgot.
    #[test]
    fn scene_residency_tracks_published_and_forgotten_slots() {
        let r = super::SceneResidency::default();
        assert!(!r.contains(1));
        r.set([(1, std::sync::Arc::from([])), (2, std::sync::Arc::from([]))], 77);
        assert!(r.contains(1) && r.contains(2));
        assert_eq!(r.bytes(), 77);
        r.forget(1);
        assert!(!r.contains(1) && r.contains(2));
        r.forget_all();
        assert!(!r.contains(2));
    }

    /// Behaviour: the published residency names the resident slots whose scenes sample a dropped
    /// texture, and no other. Why: the renderer drops those scenes at its next present, so a
    /// thread answering replays for it must stop counting them as resident when the game drops the
    /// texture, before the renderer gets there.
    #[test]
    fn scene_residency_names_the_slots_sampling_dropped_textures() {
        let r = super::SceneResidency::default();
        r.set(
            [(1, std::sync::Arc::from([3, 9])), (2, std::sync::Arc::from([4])), (3, std::sync::Arc::from([1, 9, 20]))],
            0,
        );
        assert_eq!(r.slots_sampling(&[9]), [1, 3]);
        assert_eq!(r.slots_sampling(&[5, 4]), [2]);
        assert!(r.slots_sampling(&[7]).is_empty());
        assert!(r.slots_sampling(&[]).is_empty());
    }

    use super::*;

    /// Behaviour: two sorted texture lists share a value exactly when the linear scan finds one, whichever is longer.
    /// Why: a dropped texture drops the scenes sampling it; the lookup must name the same scenes as the scan it
    /// replaced.
    #[test]
    fn sorted_lists_share_a_value_exactly_when_the_scan_finds_one() {
        let lists: Vec<Vec<u64>> = (1..40u64)
            .map(|n| {
                let mut v: Vec<u64> = (0..n * 3).map(|i| (i * 7919 + n * 13) % 997).collect();
                v.sort_unstable();
                v.dedup();
                v
            })
            .chain([Vec::new(), vec![0], vec![996], (0..997).collect()])
            .collect();
        for a in &lists {
            for b in &lists {
                assert_eq!(sorted_share_any(a, b), a.iter().any(|t| b.contains(t)), "{a:?} vs {b:?}");
            }
        }
    }

    /// Behaviour: checking 32 resident scenes of 5000 textures each against 20000 dropped textures takes under 5 ms.
    /// Why: every present runs this check with the textures dropped since the last one; the nested linear scan took
    /// seconds on a dense city that dropped many textures at once (a zoom change), stalling the render thread.
    #[test]
    fn many_dropped_textures_are_checked_against_many_scenes_quickly() {
        let scenes: Vec<Vec<u64>> = (0..32u64).map(|s| (0..5000u64).map(|i| s * 1_000_000 + i * 2).collect()).collect();
        let dead: Vec<u64> = (0..20_000u64).map(|i| 900_000_000 + i * 7919 % 1_000_003).collect();
        let started = std::time::Instant::now();
        let mut sorted = dead.clone();
        sorted.sort_unstable();
        sorted.dedup();
        let hit = scenes.iter().filter(|t| sorted_share_any(t, &sorted)).count();
        let took = started.elapsed();
        assert_eq!(hit, 0);
        if !cfg!(debug_assertions) {
            assert!(took < std::time::Duration::from_millis(5), "took {took:?}");
        }
        assert!(took < std::time::Duration::from_millis(200), "took {took:?}");
    }

    /// A scene with a buffer past the device's limits is refused instead of panicking wgpu.
    #[test]
    fn oversized_buffers_do_not_fit_the_device() {
        let gb = 1u64 << 30;
        assert!(buffers_fit_device(&[gb, 10], 10, 2 * gb, gb));
        assert!(!buffers_fit_device(&[3 * gb, 10], 10, 2 * gb, gb), "vertex buffer too large");
        assert!(!buffers_fit_device(&[gb, 10], 2 * gb, 4 * gb, gb), "storage binding too large");
    }

    /// Behaviour: the over-cap flag is raised by a capture passing its cap and cleared before the next one.
    /// Why: a capture over its cap kept being measured for about a second after it was already doomed.
    #[test]
    fn over_cap_flag_signals_and_resets() {
        reset_capture_over_cap();
        assert!(!capture_over_cap());
        signal_capture_over_cap();
        assert!(capture_over_cap());
        reset_capture_over_cap();
        assert!(!capture_over_cap());
    }

    /// The room is made for the incoming scene by evicting the oldest first.
    #[test]
    fn eviction_precedes_the_new_scene() {
        let mb = 1u64 << 20;
        let resident = [(1, 900 * mb, 3), (2, 900 * mb, 1)];
        assert_eq!(lru_evictions(&resident, 384 * mb, 1536 * mb, 16), vec![2]);
    }

    #[test]
    fn inverse_times_matrix_is_identity() {
        let m: Mat4 = [[0.8, 0.1, -0.6, 0.0], [0.0, 0.98, 0.2, 0.0], [0.6, -0.1, 0.8, 0.0], [3.0, -7.0, -120.0, 1.0]];
        let p = mul(&m, &invert(&m).unwrap());
        for (c, col) in p.iter().enumerate() {
            for (r, v) in col.iter().enumerate() {
                let want = if c == r { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-5, "[{c}][{r}] = {v}");
            }
        }
        assert!(invert(&[[0.0; 4]; 4]).is_none());
    }

    /// The LRU keeps the most recently used scenes: the oldest go first, only as many as the slot
    /// count and the byte budget need.
    #[test]
    fn lru_evicts_oldest_until_the_new_scene_fits() {
        let mb = 1u64 << 20;
        let cap = 512 * mb;
        let resident = [(1, 200 * mb, 5), (2, 200 * mb, 1), (3, 100 * mb, 9)];
        assert!(lru_evictions(&resident, 10 * mb, cap, 8).is_empty(), "fits");
        assert_eq!(lru_evictions(&resident, 100 * mb, cap, 8), vec![2], "byte cap: the oldest");
        assert_eq!(lru_evictions(&resident, 300 * mb, cap, 8), vec![2, 1], "two to fit");
        assert_eq!(lru_evictions(&resident, mb, cap, 3), vec![2], "slot cap");
        assert_eq!(lru_evictions(&resident, 600 * mb, cap, 8), vec![2, 1, 3], "everything");
    }

    /// Behaviour: with no region-tile slot resident, the pools evict exactly what the single LRU did.
    /// Why: port-only; the city's zoom slots must behave as before the region-tile pool existed.
    #[test]
    fn city_slots_evict_as_before_the_region_tile_pool() {
        let mb = 1u64 << 20;
        let cap = 512 * mb;
        let resident = [(1, 200 * mb, 5), (2, 200 * mb, 1), (3, 100 * mb, 9)];
        for (incoming, max) in [(10, 8), (100, 8), (300, 8), (1, 3), (600, 8)] {
            assert_eq!(
                pool_evictions(&resident, 7, incoming * mb, cap, max, MAX_REGION_TILE_SLOTS),
                lru_evictions(&resident, incoming * mb, cap, max),
                "incoming {incoming} MB, {max} slots"
            );
        }
    }

    /// Every key a city scene can take: the logical slots (camera mode, zoom, rotation) and the parts of a split
    /// scene (the logical key with tag 1, 2 or `0x10 + tile` in bits 24..32).
    fn every_city_key() -> Vec<u64> {
        let mut keys = vec![DEFAULT_SLOT];
        for mode in 0..3u64 {
            for zoom in 0..=0xFFu64 {
                for rotation in [0u64, 1, 2, 3, 0xFF] {
                    let base = (mode << 16) | (zoom << 8) | rotation;
                    keys.push(base);
                    keys.extend([1u64, 2].into_iter().chain(0x10..0x20).map(|tag| base | (tag << 24)));
                }
            }
        }
        keys
    }

    /// Behaviour: a region-tile key never equals a city key or a split-part key, every region-tile key is told
    /// apart from every city key by its tag alone, and distinct (tile, zoom, rotation, night) give distinct keys.
    /// Why: port-only; the region-tile pool and the city's pool are separated by the key alone, so a collision
    /// would let a neighbour's scene overwrite or evict a scene the active city is drawn from.
    #[test]
    fn region_tile_keys_never_collide() {
        let city = every_city_key();
        for &k in &city {
            assert!(!is_region_tile_slot(k), "city key {k:#x} taken for a region tile");
        }
        let city: std::collections::HashSet<u64> = city.into_iter().collect();
        let mut tiles = std::collections::HashSet::new();
        for tile in (0..300u32).chain([0xFFFF, 0x1_0005]) {
            for zoom in 1..=5u8 {
                for rotation in 0..4u8 {
                    for night in [false, true] {
                        let key = region_tile_slot_key(tile, zoom, rotation, night);
                        assert!(is_region_tile_slot(key), "{key:#x}");
                        assert!(!city.contains(&key), "{key:#x} collides with a city key");
                        assert!(key >= 1 << 40, "{key:#x} sits above every city key");
                        if tile <= 0xFFFF {
                            assert!(tiles.insert(key), "{key:#x} given twice");
                        }
                    }
                }
            }
        }
        assert_eq!(region_tile_slot_key(5, 3, 2, true), REGION_TILE_TAG | (5 << 16) | (3 << 8) | 0x80 | 2);
        assert_eq!(region_tile_slot_key(7, 1, 6, false), region_tile_slot_key(7, 1, 2, false), "rotation is 2 bits");
        for other in [0xB0_0000u64, 0xB6 << 40, 0xB8 << 40, (0xB7 << 40) | (1 << 48), u64::MAX] {
            assert!(!is_region_tile_slot(other), "{other:#x}");
        }
    }

    /// Behaviour: a full region-tile pool evicts its own oldest scene, never a city scene; over the byte budget a
    /// region-tile scene empties its own pool and still spares every city scene, even when it then does not fit.
    /// Why: port-only; the neighbouring cities must never push out the zoom slots the active city is drawn from.
    #[test]
    fn pool_never_evicts_city_slots_for_tiles() {
        let mb = 1u64 << 20;
        let mut resident: Vec<(u64, u64, u64)> = (0..4).map(|i| (i, 10 * mb, 100 + i)).collect();
        resident.extend([(0x01_0305 | (0x12 << 24), 10 * mb, 1)]);
        resident.extend(
            (0..MAX_REGION_TILE_SLOTS as u32).map(|i| (region_tile_slot_key(i, 3, 0, false), mb, 200 + u64::from(i))),
        );
        let incoming = region_tile_slot_key(900, 3, 1, false);
        let out = pool_evictions(&resident, incoming, mb, 1024 * mb, MAX_RETAINED_SLOTS, MAX_REGION_TILE_SLOTS);
        assert_eq!(out, vec![region_tile_slot_key(0, 3, 0, false)], "the oldest region tile only");
        // Over the byte budget a region tile empties its pool and still spares the city.
        let out = pool_evictions(&resident, incoming, 2000 * mb, 100 * mb, MAX_RETAINED_SLOTS, MAX_REGION_TILE_SLOTS);
        assert_eq!(out.len(), MAX_REGION_TILE_SLOTS);
        assert!(out.iter().all(|&k| is_region_tile_slot(k)), "{out:#x?}");
        // A city scene arriving over budget: region tiles go before any city scene.
        let back = |i: u32, used| (region_tile_slot_key(i, 1, 0, false), 100 * mb, used);
        let resident = [(1, 300 * mb, 1), (2, 300 * mb, 2), back(0, 50), back(1, 60)];
        let out = pool_evictions(&resident, 3, 300 * mb, 1000 * mb, MAX_RETAINED_SLOTS, MAX_REGION_TILE_SLOTS);
        assert_eq!(out, vec![region_tile_slot_key(0, 1, 0, false)]);
        // Region tiles alone do not count towards the city slot cap.
        let many: Vec<_> = (0..40).map(|i| back(i, u64::from(i))).collect();
        assert!(pool_evictions(&many, 3, mb, 1 << 50, 2, MAX_REGION_TILE_SLOTS).is_empty());
        // Over the cap of city slots the oldest city scene goes, and no region tile.
        let resident = [(1, mb, 1), (2, mb, 2), back(0, 0)];
        assert_eq!(pool_evictions(&resident, 3, mb, 4096 * mb, 2, MAX_REGION_TILE_SLOTS), vec![1]);
    }

    /// Behaviour: a plant draw's block (a tree or ground cover) keeps its model transform; every other draw's
    /// moves into its vertices.
    /// Why: a plant's shadow is cast from where the plant stands on the ground (a tree's card at its foot, ground
    /// cover just above it), and the shader finds that foot through the draw's modelview.
    #[test]
    fn plant_blocks_keep_their_modelview() {
        let block = |class: DrawClass| {
            let mut b = [0u32; BLOCK_WORDS];
            for (i, w) in b[BLOCK_MODELVIEW..BLOCK_MODELVIEW + 16].iter_mut().enumerate() {
                *w = (if i % 5 == 0 { 1.0f32 } else { 0.0 }).to_bits();
            }
            b[BLOCK_MODELVIEW + 12] = 30.0f32.to_bits();
            b[BLOCK_CLASS] = class.id().to_f32_lossy().to_bits();
            b
        };
        let mut building = block(DrawClass::Building);
        assert!(bake_modelview(&mut building).is_some());
        assert_eq!(f32::from_bits(building[BLOCK_MODELVIEW + 12]), 0.0, "moved into the vertices");
        let mut flora = block(DrawClass::Flora);
        let kept = flora;
        assert!(bake_modelview(&mut flora).is_none());
        assert_eq!(flora, kept);
        let mut cover = block(DrawClass::GroundCover);
        let kept = cover;
        assert!(bake_modelview(&mut cover).is_none());
        assert_eq!(cover, kept);
    }

    /// A dense mega-city's closest-zoom scene (220 MB) stays under the per-scene cap and next to
    /// the other zooms' under the total; the override lowers or raises both ceilings.
    #[test]
    fn retained_budget_holds_a_mega_city_and_follows_the_override() {
        let mb = 1u64 << 20;
        let default = retained_total_budget(None);
        assert_eq!(default, MAX_RETAINED_TOTAL_BYTES);
        assert!(220 * mb <= retained_scene_cap(default));
        let zooms = [(0, 59 * mb, 0), (1, 95 * mb, 1), (2, 121 * mb, 2), (3, 149 * mb, 3)];
        assert!(lru_evictions(&zooms, 220 * mb, default, MAX_RETAINED_SLOTS).is_empty(), "all five stay");

        let small = retained_total_budget(Some("200"));
        assert_eq!((small, retained_scene_cap(small)), (200 * mb, 200 * mb), "a lower ceiling binds both");
        assert_eq!(retained_total_budget(Some(" 2048 ")), 2048 * mb);
        assert_eq!(retained_scene_cap(2048 * mb), MAX_RETAINED_BYTES, "one scene never passes its cap");
        for bad in ["", "0", "lots", "-1"] {
            assert_eq!(retained_total_budget(Some(bad)), MAX_RETAINED_TOTAL_BYTES, "{bad:?}");
        }
    }

    #[test]
    fn camera_block_layout() {
        let b = camera_bytes(&IDENTITY, &IDENTITY, true, false, None);
        assert_eq!(&b[0..4], &1.0f32.to_le_bytes());
        assert_eq!(&b[128..132], &1u32.to_le_bytes());
        assert_eq!(&b[132..144], &[0; 12]);
        assert_eq!(&b[144..148], &1.0f32.to_le_bytes(), "light scale 1 without a relight");
        let live = camera_bytes(&IDENTITY, &IDENTITY, false, true, None);
        assert_eq!(&live[128..132], &[0; 4], "replay camera off");
        assert_eq!(&live[132..136], &1u32.to_le_bytes(), "sharp mip on");
        assert_eq!(&live[136..144], &[0; 8]);
        let lit = camera_bytes(&IDENTITY, &IDENTITY, true, false, Some([0.5, 0.25, 2.0]));
        assert_eq!(&lit[136..140], &1u32.to_le_bytes(), "relight on");
        assert_eq!(&lit[144..148], &0.5f32.to_le_bytes());
        assert_eq!(&lit[148..152], &0.25f32.to_le_bytes());
        assert_eq!(&lit[152..156], &2.0f32.to_le_bytes());
    }

    #[test]
    fn relight_scale_is_now_over_captured() {
        assert_eq!(relight_scale(None, Some([1.0; 3])), None, "capture light unknown");
        assert_eq!(relight_scale(Some([1.0; 3]), None), None, "light now unknown");
        assert_eq!(relight_scale(Some([0.5; 3]), Some([0.5; 3])), None, "same light: exact pixels");
        assert_eq!(relight_scale(Some([0.5, 0.8, 0.0]), Some([0.25, 0.8, 0.3])), Some([0.5, 1.0, 1.0]));
    }
}
